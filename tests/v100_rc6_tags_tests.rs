//! 1.0.0-rc.6: which test a requirement tag is about (CP-74, the static part
//! of the 1.0.0-rc.5 audit).

use codeproof::analyzer::{ScannedFile, UnboundTag, analyze_source, unbound_tags};
use codeproof::language::Language;
use codeproof::model::TestCase;

/// How each language writes a file with a charge test, something in between
/// and a test of zero.
struct Lang {
    name: &'static str,
    language: Language,
    path: &'static str,
    pre: &'static str,
    post: &'static str,
    /// What stands before a comment's text.
    comment: &'static str,
    /// An attribute, annotation or decorator line.
    attribute: Option<&'static str>,
    /// A test named `%`.
    test: &'static str,
    /// The row of `test` that a comment may follow, being its signature.
    signature: usize,
    /// A commented-out assertion.
    old: &'static str,
}

const LANGS: &[Lang] = &[
    Lang {
        name: "go",
        language: Language::Go,
        path: "pay_test.go",
        pre: "package pay\n\nimport \"testing\"\n\n",
        post: "",
        comment: "// ",
        attribute: None,
        test: "func Test%(t *testing.T) {\n\tif Pay(1) != 1 {\n\t\tt.Fatal(\"bad\")\n\t}\n}\n",
        signature: 0,
        old: "assert.Equal(t, 1, Pay(1))",
    },
    Lang {
        name: "js",
        language: Language::JavaScript,
        path: "test/pay.test.js",
        pre: "const test = require('node:test');\nconst assert = require('node:assert/strict');\n\n",
        post: "",
        comment: "// ",
        attribute: None,
        test: "test('%', () => {\n  assert.equal(pay(1), 1);\n});\n",
        signature: 0,
        old: "assert.equal(pay(1), 1);",
    },
    Lang {
        name: "js in a describe",
        language: Language::TypeScript,
        path: "test/pay.test.ts",
        pre: "describe('pay', () => {\n",
        post: "});\n",
        comment: "  // ",
        attribute: None,
        test: "  it('%', () => {\n    expect(pay(1)).toBe(1);\n  });\n",
        signature: 0,
        old: "expect(pay(1)).toBe(1);",
    },
    Lang {
        name: "python",
        language: Language::Python,
        path: "test_pay.py",
        pre: "from pay import pay\n\n\n",
        post: "",
        comment: "# ",
        attribute: Some("@pytest.mark.slow\n"),
        test: "def test_%():\n    assert pay(1) == 1\n",
        signature: 0,
        old: "assert pay(1) == 1",
    },
    Lang {
        name: "ruby",
        language: Language::Ruby,
        path: "test/pay_test.rb",
        pre: "class PayTest < Minitest::Test\n",
        post: "end\n",
        comment: "  # ",
        attribute: None,
        test: "  def test_%\n    assert_equal 1, pay(1)\n  end\n",
        signature: 0,
        old: "assert_equal 1, pay(1)",
    },
    Lang {
        name: "rspec",
        language: Language::Ruby,
        path: "spec/pay_spec.rb",
        pre: "RSpec.describe Pay do\n",
        post: "end\n",
        comment: "  # ",
        attribute: None,
        test: "  it \"%\" do\n    expect(pay(1)).to eq(1)\n  end\n",
        signature: 0,
        old: "expect(pay(1)).to eq(1)",
    },
    Lang {
        name: "java",
        language: Language::Java,
        path: "src/test/java/PayTest.java",
        pre: "class PayTest {\n",
        post: "}\n",
        comment: "    // ",
        attribute: Some("    @DisplayName(\"x\")\n"),
        test: "    @Test\n    void t%() {\n        assertEquals(1, Pay.pay(1));\n    }\n",
        signature: 1,
        old: "assertEquals(1, Pay.pay(1));",
    },
    Lang {
        name: "kotlin",
        language: Language::Kotlin,
        path: "src/test/kotlin/PayTest.kt",
        pre: "class PayTest {\n",
        post: "}\n",
        comment: "    // ",
        attribute: Some("    @DisplayName(\"x\")\n"),
        test: "    @Test\n    fun t%() {\n        assertEquals(1, pay(1))\n    }\n",
        signature: 1,
        old: "assertEquals(1, pay(1))",
    },
    Lang {
        name: "csharp",
        language: Language::CSharp,
        path: "tests/PayTests.cs",
        pre: "using Xunit;\n\npublic class PayTests\n{\n",
        post: "}\n",
        comment: "    // ",
        attribute: Some("    [Trait(\"a\", \"b\")]\n"),
        test: "    [Fact]\n    public void T%()\n    {\n        Assert.Equal(1, Pay.One(1));\n    }\n",
        signature: 1,
        old: "Assert.Equal(1, Pay.One(1));",
    },
    Lang {
        name: "rust",
        language: Language::Rust,
        path: "tests/pay.rs",
        pre: "",
        post: "",
        comment: "// ",
        attribute: Some("#[should_panic]\n"),
        test: "#[test]\nfn t%() {\n    assert_eq!(pay(1), 1);\n}\n",
        signature: 1,
        old: "assert_eq!(pay(1), 1);",
    },
    Lang {
        name: "proptest",
        language: Language::Rust,
        path: "tests/pay.rs",
        pre: "proptest! {\n",
        post: "}\n",
        comment: "    // ",
        attribute: None,
        test: "    #[test]\n    fn t%(n in 0..9) {\n        prop_assert_eq!(pay(n), n);\n    }\n",
        signature: 1,
        old: "prop_assert_eq!(pay(n), n);",
    },
];

impl Lang {
    fn hash(&self) -> bool {
        self.comment.trim() == "#"
    }

    /// A test, each `%` the name.
    fn t(&self, name: &str) -> String {
        self.test.replace('%', name)
    }

    /// A comment row.
    fn c(&self, text: &str) -> String {
        format!("{}{text}\n", self.comment)
    }

    /// `code` with every row commented out.
    fn out(&self, code: &str) -> String {
        let margin = self.comment.len() - self.comment.trim_start().len();
        code.lines()
            .map(|l| {
                let l = l.get(margin..).unwrap_or(l);
                format!("{}{l}\n", self.comment)
            })
            .collect()
    }

    /// A test with `row` put in before its row `at`.
    fn with_row(&self, name: &str, at: usize, row: &str) -> String {
        let t = self.t(name);
        let mut rows: Vec<&str> = t.split_inclusive('\n').collect();
        rows.insert(at.min(rows.len()), row);
        rows.concat()
    }

    /// Between the signature and the body's first statement.
    fn body(&self) -> usize {
        // C# has its brace on a row of its own.
        self.signature + if self.name == "csharp" { 2 } else { 1 }
    }

    fn file(&self, middle: &str) -> String {
        format!(
            "{}{}\n{middle}{}{}",
            self.pre,
            self.t("Charge"),
            self.t("Zero"),
            self.post
        )
    }

    fn tests(&self, source: &str) -> Vec<TestCase> {
        analyze_source(self.path, self.language, source)
            .unwrap()
            .tests
    }

    /// The initials of the tests that `PAY-2` is about.
    fn bound(&self, source: &str) -> String {
        let mut tests = self.tests(source);
        tests.sort_by_key(|t| t.line);
        tests
            .iter()
            .filter(|t| t.requirement_ids.iter().any(|i| i == "PAY-2"))
            .map(|t| {
                let n = t
                    .name
                    .trim_start_matches("test_")
                    .trim_start_matches("Test");
                let n = n.strip_prefix(['t', 'T']).unwrap_or(n);
                n.chars().next().unwrap()
            })
            .collect()
    }

    fn unbound(&self, source: &str) -> Vec<UnboundTag> {
        let f = ScannedFile {
            abs_path: self.path.into(),
            rel_path: self.path.into(),
            language: self.language,
            source: source.into(),
        };
        unbound_tags(&[f], &self.tests(source))
    }
}

/// A name, the tests expected to hold the tag, and how a language writes it.
type Case<'a> = (&'a str, &'a str, &'a dyn Fn(&Lang) -> Option<String>);

/// Each case: a name, whom the tag is about, and what stands between the two
/// tests of the file, `None` where the language has no such form.
fn check(cases: &[Case<'_>]) {
    let mut wrong = Vec::new();
    for l in LANGS {
        for (name, about, middle) in cases {
            let Some(middle) = middle(l) else { continue };
            let source = l.file(&middle);
            let got = l.bound(&source);
            if got != *about {
                wrong.push(format!(
                    "{}, {name}: about {got:?}, not {about:?}\n{source}",
                    l.name
                ));
            }
            // What binds to nothing is said.
            let unbound = l.unbound(&source);
            if about.is_empty() != unbound.iter().any(|u| u.id == "PAY-2") {
                wrong.push(format!("{}, {name}: unbound {unbound:?}", l.name));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

const TAG: &str = "@req(PAY-2)";

// Commenting out a failing test left its tag to the next test of the file,
// across blank lines, and the requirement stayed Verified · tested.
// @req(CP-74)
#[test]
fn the_tag_of_a_commented_out_or_deleted_test_goes_to_no_other_test() {
    check(&[
        ("kept", "R", &|l| {
            Some(format!("{}{}\n", l.c(TAG), l.t("Refund")))
        }),
        ("commented out, blank line", "", &|l| {
            Some(format!("{}{}\n", l.c(TAG), l.out(&l.t("Refund"))))
        }),
        ("commented out, touching the next test", "", &|l| {
            Some(format!("{}{}", l.c(TAG), l.out(&l.t("Refund"))))
        }),
        ("the tag commented out too", "", &|l| {
            Some(l.out(&format!("{}{}", l.c(TAG), l.t("Refund"))))
        }),
        ("prose, then commented out", "", &|l| {
            Some(format!(
                "{}{}{}",
                l.c(TAG),
                l.c("Refunds are negative charges."),
                l.out(&l.t("Refund"))
            ))
        }),
        ("a tag inside the commented-out test", "", &|l| {
            Some(l.out(&l.with_row("Refund", l.body(), &l.c(TAG))))
        }),
        ("the same, blank line", "", &|l| {
            Some(l.out(&l.with_row("Refund", l.body(), &l.c(TAG))) + "\n")
        }),
        ("deleted, tag left", "", &|l| {
            Some(format!("{}\n", l.c(TAG)))
        }),
        ("block comment around the test", "", &|l| {
            (!l.hash()).then(|| format!("{}/*\n{}*/\n", l.c(TAG), l.t("Refund")))
        }),
        ("block comment around both", "", &|l| {
            (!l.hash()).then(|| format!("/*\n{}{}*/\n", l.c(TAG), l.t("Refund")))
        }),
        ("commented out with its attribute left out", "", &|l| {
            l.attribute
                .map(|a| format!("{}{}{}", l.c(TAG), l.out(a), l.out(&l.t("Refund"))))
        }),
        ("two tests commented out", "", &|l| {
            Some(format!(
                "{}{}{}",
                l.c(TAG),
                l.out(&l.t("Refund")),
                l.out(&l.t("Other"))
            ))
        }),
    ]);
}

// A tag also went to the next test from a comment behind the previous one,
// and from a sentence that says the requirement is not covered.
// @req(CP-74)
#[test]
fn a_tag_that_speaks_of_something_else_binds_to_nothing() {
    check(&[
        ("behind the previous test's end", "", &|l| {
            // The last row of a Python test is a statement of the test.
            (l.name != "python").then(|| {
                let t = l.t("Refund");
                format!("{}  {}\n", t.trim_end(), l.c(TAG).trim())
            })
        }),
        ("to do, blank line", "", &|l| {
            Some(l.c("TODO: write a test for @req(PAY-2)") + "\n")
        }),
        ("to do", "", &|l| {
            Some(l.c("TODO: write a test for @req(PAY-2)"))
        }),
        ("to do, over two lines", "", &|l| {
            Some(l.c("TODO: write a test for") + &l.c(TAG))
        }),
        ("to do, afterwards", "", &|l| Some(l.c("@req(PAY-2) TODO"))),
        ("to do, no brackets", "", &|l| {
            Some(l.c("todo: req: PAY-2 is missing"))
        }),
        ("needs a test", "", &|l| {
            Some(l.c("We still need a test for @req(PAY-2)."))
        }),
        ("see also", "", &|l| Some(l.c("See also @req(PAY-2)"))),
        ("see, in brackets", "", &|l| {
            Some(l.c("Zero is a charge (see @req(PAY-2))."))
        }),
        ("unlike", "", &|l| {
            Some(l.c("Unlike @req(PAY-2), never negative."))
        }),
        ("does not cover", "", &|l| {
            Some(l.c("Does not cover @req(PAY-2), see issue 12."))
        }),
        ("doesn't cover", "", &|l| {
            Some(l.c("This doesn't cover the refunds of @req(PAY-2)"))
        }),
        ("not covered", "", &|l| {
            Some(l.c("req: PAY-2 is not covered yet"))
        }),
        ("tested elsewhere", "", &|l| {
            Some(l.c("@req(PAY-2) is tested in refund_test."))
        }),
        ("no test", "", &|l| {
            Some(l.c("There is no test for @req(PAY-2)"))
        }),
        // Controls: prose that says what the code does.
        ("says what is refused", "Z", &|l| {
            Some(l.c("Never refunds more than was paid. @req(PAY-2)"))
        }),
        ("a rule with a not", "Z", &|l| {
            Some(l.c("A refund does not exceed the charge @req(PAY-2)"))
        }),
        ("todo items", "Z", &|l| {
            Some(l.c("Sorts todo items @req(PAY-2)"))
        }),
        ("a to-do of its own sentence", "Z", &|l| {
            Some(l.c("TODO: tidy this up. @req(PAY-2)"))
        }),
        ("a to-do above", "Z", &|l| {
            Some(l.c("TODO: tidy this up") + &l.c(TAG))
        }),
        ("an issue number", "Z", &|l| {
            Some(l.c("#12 refunds @req(PAY-2)"))
        }),
        ("covers", "Z", &|l| Some(l.c("Covers req: PAY-2."))),
    ]);
}

// What the rule must leave alone.
// @req(CP-74)
#[test]
fn a_tag_that_touches_a_test_is_about_it() {
    check(&[
        ("tag, attribute, test", "R", &|l| {
            l.attribute
                .map(|a| format!("{}{a}{}\n", l.c(TAG), l.t("Refund")))
        }),
        ("attribute, tag, test", "R", &|l| {
            l.attribute
                .map(|a| format!("{a}{}{}\n", l.c(TAG), l.t("Refund")))
        }),
        ("tag, prose, test", "R", &|l| {
            Some(l.c(TAG) + &l.c("Refunds are negative charges.") + &l.t("Refund") + "\n")
        }),
        ("prose, tag, test", "R", &|l| {
            Some(l.c("Refunds are negative charges.") + &l.c(TAG) + &l.t("Refund") + "\n")
        }),
        ("tag, lint directive, test", "R", &|l| {
            Some(l.c(TAG) + &l.c("eslint-disable-next-line no-undef") + &l.t("Refund") + "\n")
        }),
        ("tag in a prose line", "R", &|l| {
            Some(l.c("Refunds are negative. @req(PAY-2)") + &l.t("Refund") + "\n")
        }),
        ("block doc", "R", &|l| {
            (!l.hash()).then(|| {
                format!(
                    "/**\n * Refund.\n *\n * @req(PAY-2)\n */\n{}\n",
                    l.t("Refund")
                )
            })
        }),
        ("block doc on one line", "R", &|l| {
            (!l.hash()).then(|| format!("/* @req(PAY-2) */\n{}\n", l.t("Refund")))
        }),
        ("old test commented out, tag, test", "R", &|l| {
            Some(l.out(&l.t("Old")) + &l.c(TAG) + &l.t("Refund") + "\n")
        }),
        ("tag, old assertion, test", "R", &|l| {
            Some(l.c(TAG) + &l.c(l.old) + &l.t("Refund") + "\n")
        }),
        ("two tags", "R", &|l| {
            Some(l.c("@req(PAY-9)") + &l.c(TAG) + &l.t("Refund") + "\n")
        }),
        ("a list", "R", &|l| {
            Some(l.c("@req(PAY-9, PAY-2)") + &l.t("Refund") + "\n")
        }),
        ("first line of the body", "R", &|l| {
            Some(l.with_row("Refund", l.body(), &l.c(TAG)) + "\n")
        }),
        ("first line of the body, blank line", "R", &|l| {
            Some(l.with_row("Refund", l.body(), &(l.c(TAG) + "\n")) + "\n")
        }),
        ("behind the signature", "R", &|l| {
            let t = l.t("Refund");
            let rows: Vec<String> = t
                .lines()
                .enumerate()
                .map(|(i, r)| {
                    let tag = if i == l.signature {
                        format!(" {}", l.c(TAG).trim())
                    } else {
                        String::new()
                    };
                    format!("{r}{tag}\n")
                })
                .collect();
            Some(rows.concat() + "\n")
        }),
        ("above a statement of the body", "R", &|l| {
            let at = l.body() + 1;
            let row = l.t("Refund");
            let statement = row.lines().nth(l.body()).unwrap().to_string() + "\n";
            (l.name != "go").then(|| l.with_row("Refund", at, &(l.c(TAG) + &statement)) + "\n")
        }),
        ("behind a statement of the body", "R", &|l| {
            let row = l.t("Refund");
            let statement = row.lines().nth(l.body()).unwrap();
            let row = row.replacen(statement, &format!("{statement} {}", l.c(TAG).trim()), 1);
            Some(row + "\n")
        }),
    ]);
}

// In a body, a tag was read from strings and from above commented-out code.
// @req(CP-74)
#[test]
fn a_tag_in_a_body_is_about_the_statement_it_touches() {
    let body = |l: &Lang, extra: &str| -> String {
        // Behind the last statement, before the end.
        let t = l.t("Refund");
        let end = t.lines().count() - usize::from(l.name != "python");
        l.with_row("Refund", end, extra)
    };
    check(&[
        ("above a commented-out assertion", "", &|l| {
            Some(body(l, &(l.c(TAG) + &l.c(l.old))) + "\n")
        }),
        ("the same, before a statement", "", &|l| {
            let row = l.t("Refund");
            let statement = row.lines().nth(l.body()).unwrap().to_string() + "\n";
            (l.name != "go").then(|| {
                l.with_row(
                    "Refund",
                    l.body() + 1,
                    &(l.c(TAG) + &l.c(l.old) + &statement),
                ) + "\n"
            })
        }),
        ("to do", "", &|l| {
            Some(body(l, &l.c("TODO req: PAY-2 is not covered yet")) + "\n")
        }),
        ("left before the end", "", &|l| {
            (l.name != "python").then(|| body(l, &l.c(TAG)) + "\n")
        }),
    ]);
    // No comment at all: nothing is bound, and nothing to say about it.
    for (lang, statement) in [
        ("go", "\t_ = \"req: PAY-2 pending\"\n"),
        (
            "go",
            "\tt.Run(\"refund req: PAY-2\", func(t *testing.T) { _ = Pay(5) })\n",
        ),
        ("js", "  const s = 'req: PAY-2';\n"),
        ("python", "    s = \"req: PAY-2\"\n"),
        ("ruby", "    s = \"@req(PAY-2)\"\n"),
        ("rspec", "    s = \"@req(PAY-2)\"\n"),
        ("java", "        String s = \"@req(PAY-2)\";\n"),
        ("kotlin", "        val s = \"@req(PAY-2)\"\n"),
        ("csharp", "        var s = \"@req(PAY-2)\";\n"),
        ("rust", "    let _s = \"// @req(PAY-2)\";\n"),
        ("proptest", "        let _s = \"@req(PAY-2)\";\n"),
    ] {
        let l = LANGS.iter().find(|l| l.name == lang).unwrap();
        let source = l.file(&(l.with_row("Refund", l.body(), statement) + "\n"));
        assert_eq!(l.bound(&source), "", "{source}");
    }
}

// Forms of one language each: groups, names, docstrings, subtests.
// @req(CP-74)
#[test]
fn groups_titles_and_docstrings_carry_tags() {
    let cases: &[(&str, &str, &str, &str)] = &[
        (
            "js",
            "a.test.js",
            "RZ",
            "// @req(PAY-2)\ndescribe('refund', () => {\n  it('Refund', () => { expect(f(1)).toBe(1); });\n\n  it('Zero', () => { expect(f(0)).toBe(0); });\n});\n",
        ),
        (
            "js",
            "a.test.js",
            "RZ",
            "describe('refund', () => { // @req(PAY-2)\n  it('Refund', () => { expect(f(1)).toBe(1); });\n  it('Zero', () => { expect(f(0)).toBe(0); });\n});\n",
        ),
        (
            "js",
            "a.test.js",
            "",
            "// @req(PAY-2)\n// describe('refund', () => {\n//   it('Refund', () => { expect(f(1)).toBe(1); });\n// });\ndescribe('zero', () => {\n  it('Zero', () => { expect(f(0)).toBe(0); });\n});\n",
        ),
        (
            "js",
            "a.test.js",
            "",
            "// @req(PAY-2)\n\ndescribe('zero', () => {\n  it('Zero', () => { expect(f(0)).toBe(0); });\n});\n",
        ),
        (
            "js",
            "a.test.js",
            "R",
            "it('Refund @req(PAY-2)', () => { expect(f(1)).toBe(1); });\nit('Zero', () => { expect(f(0)).toBe(0); });\n",
        ),
        (
            "js",
            "a.test.js",
            "R",
            "it('Refund', () => { expect(f(1)).toBe(1); }); // @req(PAY-2)\nit('Zero', () => { expect(f(0)).toBe(0); });\n",
        ),
        (
            "js",
            "a.test.js",
            "Z",
            "/* @req(PAY-2) */ it('Zero', () => { expect(f(0)).toBe(0); });\n",
        ),
        (
            "js",
            "a.test.js",
            "R",
            "it('Refund', refund);\nfunction refund() {\n  // @req(PAY-2)\n  expect(f(1)).toBe(1);\n}\n",
        ),
        (
            "py",
            "test_a.py",
            "RZ",
            "# @req(PAY-2)\n@pytest.mark.slow\nclass TestRefund:\n    def test_Refund(self):\n        assert f(1) == 1\n\n    def test_Zero(self):\n        assert f(0) == 0\n",
        ),
        (
            "py",
            "test_a.py",
            "",
            "# @req(PAY-2)\n# class TestRefund:\n#     def test_Refund(self):\n#         assert f(1) == 1\nclass TestZero:\n    def test_Zero(self):\n        assert f(0) == 0\n",
        ),
        (
            "py",
            "test_a.py",
            "R",
            "def test_Refund():\n    \"\"\"Refunds. @req(PAY-2)\"\"\"\n    assert f(1) == 1\n\ndef test_Zero():\n    assert f(0) == 0\n",
        ),
        (
            "py",
            "test_a.py",
            "",
            "def test_Refund():\n    \"\"\"Refunds. Does not cover @req(PAY-2)\"\"\"\n    assert f(1) == 1\n",
        ),
        (
            "py",
            "test_a.py",
            "R",
            "def test_Refund():\n    assert f(1) == 1  # @req(PAY-2)\ndef test_Zero():\n    assert f(0) == 0\n",
        ),
        (
            "java",
            "src/test/java/ATest.java",
            "RZ",
            "/** @req(PAY-2) */\n@Tag(\"slow\")\nclass ATest {\n  @Test void Refund() { assertEquals(1, f(1)); }\n  @Test void Zero() { assertEquals(0, f(0)); }\n}\n",
        ),
        (
            "rs",
            "tests/a.rs",
            "RZ",
            "// @req(PAY-2)\nproptest! {\n    #[test]\n    fn Refund(n in 0..9) { prop_assert_eq!(f(n), n); }\n    #[test]\n    fn Zero(n in 0..1) { prop_assert_eq!(f(n), n); }\n}\n",
        ),
        (
            "rs",
            "src/a.rs",
            "RZ",
            "// @req(PAY-2)\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn Refund() { assert_eq!(f(1), 1); }\n    #[test]\n    fn Zero() { assert_eq!(f(0), 0); }\n}\n",
        ),
        (
            "rs",
            "tests/a.rs",
            "R",
            "// @req(PAY-2)\n#[test]\n\nfn Refund() { assert_eq!(f(1), 1); }\n",
        ),
        (
            "go",
            "a_test.go",
            "R",
            "package a\n\nfunc TestRefund(t *testing.T) {\n\t// @req(PAY-2)\n\tt.Run(\"refund\", func(t *testing.T) {\n\t\tif f(1) != 1 {\n\t\t\tt.Fatal(\"bad\")\n\t\t}\n\t})\n}\n",
        ),
        (
            "go",
            "a_test.go",
            "",
            "package a\n\nfunc TestZero(t *testing.T) {\n\tif f(0) != 0 {\n\t\tt.Fatal(\"bad\")\n\t}\n\t// @req(PAY-2)\n\n\tt.Run(\"zero\", func(t *testing.T) {})\n}\n",
        ),
        (
            "go",
            "a_test.go",
            "",
            "package a\r\n\r\n// @req(PAY-2)\r\n\r\nfunc TestZero(t *testing.T) {\r\n\tif f(0) != 0 {\r\n\t\tt.Fatal(\"bad\")\r\n\t}\r\n}\r\n",
        ),
        (
            "rb",
            "spec/a_spec.rb",
            "RZ",
            "# @req(PAY-2)\ndescribe Refund do\n  it \"Refund\" do\n    expect(f(1)).to eq 1\n  end\n\n  it \"Zero\" do\n    expect(f(0)).to eq 0\n  end\nend\n",
        ),
        (
            "cs",
            "ATests.cs",
            "RZ",
            "// @req(PAY-2)\n[Collection(\"a\")]\npublic class ATests\n{\n    [Fact] public void Refund() { Assert.Equal(1, F(1)); }\n    [Fact] public void Zero() { Assert.Equal(0, F(0)); }\n}\n",
        ),
    ];
    let mut wrong = Vec::new();
    for (i, (_, path, about, source)) in cases.iter().enumerate() {
        let l = Lang {
            language: Language::from_path(std::path::Path::new(path)).unwrap(),
            path,
            ..LANGS[0]
        };
        let got = l.bound(source);
        if got != *about {
            wrong.push(format!("{i}: about {got:?}, not {about:?}\n{source}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// `req: REQ-1.2` was read as `REQ-1`, and an id with a dot could never be
// tagged at all.
// @req(CP-74)
#[test]
fn an_id_is_read_whole_or_not_at_all() {
    let long = format!("REQ-{}", "9".repeat(60));
    let named = format!("@req({long})");
    for (text, ids) in [
        ("req: REQ-1.2 the discount", &["REQ-1.2"][..]),
        ("@req(REQ-1.2)", &["REQ-1.2"]),
        ("req: REQ-1#2", &["REQ-1#2"]),
        ("req: pay/auth", &["pay/auth"]),
        ("@req(SRS/12, SRS/13)", &["SRS/12", "SRS/13"]),
        ("req: Sätze-1", &["Sätze-1"]),
        ("req: REQ-1+x=2", &[]),
        ("req: REQ-1@v2", &[]),
        ("req: REQ-1(a)", &[]),
        ("prereq: REQ-1", &[]),
        (named.as_str(), &[long.as_str()]),
        // Controls: what ends an id.
        ("Covers req: REQ-1.", &["REQ-1"]),
        ("(req: REQ-1)", &["REQ-1"]),
        ("[req: REQ-1] ok", &["REQ-1"]),
        ("req: REQ-1: refunds", &["REQ-1"]),
        ("req: REQ-1, REQ-2", &["REQ-1"]),
        ("req: AUTH-1 — naïve", &["AUTH-1"]),
        ("/* req: REQ-1*/", &["REQ-1"]),
        ("REQ:REQ-1", &["REQ-1"]),
        ("@req(\"REQ-1\")", &["REQ-1"]),
        ("@REQ(REQ-1 REQ-2)", &["REQ-1", "REQ-2"]),
        ("@req()", &[]),
        ("req:", &[]),
        ("@req(REQ-1", &[]),
        ("é req: é", &["é"]),
    ] {
        assert_eq!(
            codeproof::analyzer::extract_requirement_ids(text),
            ids,
            "{text}"
        );
    }
}

/// The tests of a file that `PAY-2` is about, by their names' initials.
fn bound_in(path: &str, source: &str) -> String {
    let l = Lang {
        language: Language::from_path(std::path::Path::new(path)).unwrap(),
        path: "",
        ..LANGS[0]
    };
    let mut tests = analyze_source(path, l.language, source).unwrap().tests;
    tests.sort_by_key(|t| t.line);
    tests
        .iter()
        .filter(|t| t.requirement_ids.iter().any(|i| i == "PAY-2"))
        .filter_map(|t| t.name.trim_start_matches("test_").chars().next())
        .collect()
}

// Words of ordinary sentences (missing, removed, pending, must cover, never
// verify) took the tag from the test they describe.
// @req(CP-74)
#[test]
fn a_tag_in_a_sentence_about_the_code_keeps_its_test() {
    let about = |text: &str| {
        let go = LANGS[0].file(&LANGS[0].c(text));
        LANGS[0].bound(&go)
    };
    for text in [
        "Returns 401 when no header is sent @req(PAY-2)",
        "Returns 401 when the header is missing @req(PAY-2)",
        "@req(PAY-2) missing header",
        "@req(PAY-2): missing header",
        "@req(PAY-2) removed item",
        "@req(PAY-2) pending payment",
        "The cart is empty after the last item was removed. @req(PAY-2)",
        "The cart is empty after the last item was removed @req(PAY-2)",
        "Login fails when the account is blocked @req(PAY-2)",
        "Login fails when the user is deleted (@req(PAY-2))",
        "Order stays pending @req(PAY-2)",
        "Compare amounts to the cent @req(PAY-2)",
        "Related orders are listed @req(PAY-2)",
        "Previously paid invoices stay paid @req(PAY-2)",
        "@req(PAY-2): the policy must cover water damage",
        "@req(PAY-2) Refund must cover fees",
        "@req(PAY-2): must not validate twice",
        "@req(PAY-2) Not implemented methods return 405",
        "@req(PAY-2): never verify with an expired key",
        "@req(PAY-2): no checks are made for admins",
        "@req(PAY-2) should test the limit",
        "@req(PAY-2) Password is not checked twice",
        "@req(PAY-2): a card number is never validated client-side",
        "Input without a signature is refused @req(PAY-2)",
        "@req(PAY-2) was a customer request",
        "Refund: compare, then post @req(PAY-2)",
        "@req(PAY-2): amounts are checked in cents",
        "@req(PAY-2) is verified in the sandbox currency",
        "@req(PAY-2) The order is moved to the archive",
        "@req(PAY-2): items are moved to the archive",
        "A todo item can be closed @req(PAY-2)",
        "@req(PAY-2) todo list is sorted",
        "todo (list) is sorted @req(PAY-2)",
        "Needs two tests of the pin @req(PAY-2)",
        "Regression for #12: total was wrong when item missing: @req(PAY-2)",
        "req: PAY-2 missing amount",
        "Zero is free (see issue 12) @req(PAY-2)",
        "Tests missing amounts @req(PAY-2)",
        "The policy does not cover water damage @req(PAY-2)",
        "Whether it is paid or not @req(PAY-2)",
        "Missing test data gives a 400 @req(PAY-2)",
        "@req(PAY-2): disabled accounts cannot pay",
        "Covers @req(PAY-2), but not @req(PAY-3)",
        "Is covered by this test: @req(PAY-2)",
    ] {
        assert_eq!(about(text), "Z", "{text}");
    }
    // Controls: nothing but a disclaimer, or about a test.
    for text in [
        "@req(PAY-2) disabled for now",
        "@req(PAY-2): test disabled, flaky",
        "Disabled: @req(PAY-2)",
        "Not covered: @req(PAY-2)",
        "Not covered: @req(PAY-3), @req(PAY-2)",
        "@req(PAY-2) not yet",
        "@req(PAY-2) - no longer tested here",
        "@req(PAY-2) (moved to refund_test.go)",
        "@req(PAY-2) temporarily commented out",
        "@req(PAY-2) disabled until the sandbox is back",
        "Broken, see JIRA-1: @req(PAY-2)",
        "Skip @req(PAY-2)",
        "@req(PAY-2) skipped",
        "Out of scope: @req(PAY-2)",
        "Depends on @req(PAY-2)",
        "Blocks @req(PAY-2)",
        "Next: @req(PAY-2)",
        "Used to cover @req(PAY-2)",
        "Replaces the test of @req(PAY-2)",
        "Todo: @req(PAY-2)",
        "todo(sam): @req(PAY-2)",
        "@req(PAY-2) - deleted",
        "@req(PAY-2) is missing",
        "Works without @req(PAY-2)",
        "Covers everything except @req(PAY-2)",
        "Covers @req(PAY-3), but not @req(PAY-2)",
        "See the refund rules in @req(PAY-2)",
        "The happy path does not cover @req(PAY-2)",
        "@req(PAY-2) has no test yet",
        "@req(PAY-2) needs a test",
        "@req(PAY-2) should be tested",
        "The test is disabled @req(PAY-2)",
        "Add a test for refunds @req(PAY-2)",
        "@req(PAY-2) isn't verified here",
    ] {
        assert_eq!(about(text), "", "{text}");
    }
}

// A commented-out test on one line, a loop of tests and a row of a table left
// their tag to the test or the row below.
// @req(CP-74)
#[test]
fn a_commented_out_test_of_any_form_keeps_its_tag() {
    let js = |old: &str| {
        (
            "a.test.js",
            format!("// @req(PAY-2)\n{old}test('Zero', () => {{\n  assert.equal(f(0), 0);\n}});\n"),
        )
    };
    let rb = |old: &str| {
        (
            "spec/a_spec.rb",
            format!(
                "describe \"pay\" do\n  # @req(PAY-2)\n{old}  it \"Zero\" do\n    expect(f(0)).to eq 0\n  end\nend\n"
            ),
        )
    };
    let go = |old: &str| {
        (
            "a_test.go",
            format!(
                "package a\n\nfunc TestPay(t *testing.T) {{\n\tfor _, c := range []struct{{ in, want int }}{{\n\t\t{{0, 0}},\n\t\t// @req(PAY-2)\n{old}\t\t{{7, 7}},\n\t}} {{\n\t\tif f(c.in) != c.want {{\n\t\t\tt.Fatal(\"bad\")\n\t\t}}\n\t}}\n}}\n"
            ),
        )
    };
    let py = |old: &str| {
        (
            "test_a.py",
            format!(
                "def test_Zero():\n    for a, b in [\n        (0, 0),\n        # @req(PAY-2)\n{old}        (1, 1),\n    ]:\n        assert f(a) == b\n"
            ),
        )
    };
    let java = |old: &str| {
        (
            "src/test/java/ATest.java",
            format!(
                "class ATest {{\n    @ParameterizedTest\n    @CsvSource({{\n        \"0,0\",\n        // @req(PAY-2)\n{old}        \"1,1\"\n    }})\n    void Zero(int a, int b) {{ assertEquals(b, f(a)); }}\n}}\n"
            ),
        )
    };
    let cs = |old: &str| {
        (
            "ATests.cs",
            format!(
                "public class ATests\n{{\n    [Theory]\n    [InlineData(0, 0)]\n    // @req(PAY-2)\n{old}    [InlineData(1, 1)]\n    public void Zero(int a, int b) {{ Assert.Equal(b, F(a)); }}\n}}\n"
            ),
        )
    };
    let fact = |old: &str| {
        (
            "ATests.cs",
            format!(
                "public class ATests\n{{\n    // @req(PAY-2)\n{old}    [Fact]\n    public void Zero() {{ Assert.Equal(0, F(0)); }}\n}}\n"
            ),
        )
    };
    let rs = |old: &str| {
        (
            "tests/a.rs",
            format!(
                "#[rstest]\n#[case(0, 0)]\n// @req(PAY-2)\n{old}#[case(1, 1)]\nfn Zero(#[case] a: i32, #[case] b: i32) {{ assert_eq!(f(a), b); }}\n"
            ),
        )
    };
    let kt = |old: &str| {
        (
            "src/test/kotlin/ATest.kt",
            format!(
                "class ATest : StringSpec({{\n    // @req(PAY-2)\n{old}    \"Zero\" {{\n        f(0) shouldBe 0\n    }}\n}})\n"
            ),
        )
    };
    // The name of Go's test and of Python's begins with these.
    for ((path, source), about) in [
        // Controls: nothing between the tag and what is live.
        (js(""), "Z"),
        (rb(""), "Z"),
        (go(""), "T"),
        (py(""), "Z"),
        (java(""), "Z"),
        (cs(""), "Z"),
        (fact(""), "Z"),
        (rs(""), "Z"),
        (kt(""), "Z"),
        (
            js("// for (const n of [-5, -7]) test(`refund ${n}`, () => assert.equal(f(n), n));\n"),
            "",
        ),
        (
            js("// [-5, -7].forEach((n) => test(`refund ${n}`, () => assert.equal(f(n), n)));\n"),
            "",
        ),
        (js("// test(refundName, same(-5));\n"), ""),
        (js("// it(name, refund)\n"), ""),
        (
            js("// test.only.each`\n//   a | b\n//   ${1} | ${1}\n// `('$a', check);\n"),
            "",
        ),
        (rb("  # it { expect(f(-5)).to eq(-5) }\n"), ""),
        (rb("  # its(:total) { should eq 5 }\n"), ""),
        (
            rb("  # it name do\n  #   expect(f(-5)).to eq(-5)\n  # end\n"),
            "",
        ),
        (go("\t\t// {-5, -5},\n"), ""),
        (go("\t\t// {in: -5, want: -5}, // refund\n"), ""),
        (py("        # (-5, -5),\n"), ""),
        (py("        # pytest.param(-5, -5, id=\"refund\"),\n"), ""),
        (java("        // \"-5,-5\",\n"), ""),
        (cs("    // [InlineData(5, -5)]\n"), ""),
        (
            fact(
                "    // [Trait(\"a\", \"b\"), Fact]\n    // public void Refund() => Assert.Equal(1, F(1));\n",
            ),
            "",
        ),
        (rs("// #[case(5, -5)]\n"), ""),
        (
            kt("    // \"refund\" {\n    //     f(5) shouldBe -5\n    // }\n"),
            "",
        ),
        // Controls: prose, an assertion that was replaced, a mark that was
        // taken off, and an old case above the tag.
        (js("// test(s) of the smallest amount\n"), "Z"),
        (
            js("// The body is:\n// {\n//   \"amount\": 0,\n// }\n"),
            "Z",
        ),
        (js("// (see the price list, page 3),\n"), "Z"),
        (js("// assert.equal(f(1), 1);\n"), "Z"),
        (rb("  # it will do\n"), "Z"),
        (go("\t\t// (the smallest, and largest),\n"), "T"),
        (py("        # \"one\" and \"two\" are words,\n"), "Z"),
        (fact("    // [Ignore]\n"), "Z"),
        (js("// test('Old', () => check(1));\n// @req(PAY-2)\n"), "Z"),
        (go("\t\t// {-5, -5},\n\t\t// @req(PAY-2)\n"), "T"),
    ] {
        assert_eq!(bound_in(path, &source), about, "{source}");
    }
}

// Each tag in a body read its whole comment, and each row of it the rest.
// @req(CP-74)
#[test]
fn many_tags_in_one_comment_are_read_in_linear_time() {
    let forms: [&dyn Fn(usize) -> String; 4] = [
        &|i| format!("\t// @req(P-{i})\n\t// t.Run(\"x\", func(t *testing.T) {{ check(t, 1) }})\n"),
        &|i| format!("\t// func TestX(t *testing.T) {{\n\t//   @req(P-{i})\n"),
        &|i| format!("\t// @req(P-{i})\n"),
        &|i| format!("{}@req(P-{i})", if i == 0 { "\t// " } else { " " }),
    ];
    for (i, form) in forms.iter().enumerate() {
        let took = |n: usize| {
            let rows: String = (0..n).map(form).collect();
            let source = format!(
                "package a\n\nfunc TestA(t *testing.T) {{\n{rows}\n\tif f(1) != 1 {{\n\t\tt.Fatal(1)\n\t}}\n}}\n"
            );
            (0..3)
                .map(|_| {
                    let start = std::time::Instant::now();
                    analyze_source("a_test.go", Language::Go, &source).unwrap();
                    start.elapsed()
                })
                .min()
                .unwrap()
        };
        let (small, large) = (took(500), took(4000));
        // Eight times the tags; 64 times were the least before.
        assert!(
            large < small * 24 || large.as_millis() < 300,
            "form {i}: 500 tags {small:?}, 4000 tags {large:?}"
        );
    }
}
