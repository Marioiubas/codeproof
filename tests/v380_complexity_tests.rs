//! v0.38.0: hostile shapes of input cost time in proportion to their size
//! (CP-66).
//!
//! tree-sitter's `parent()`, `prev_sibling()` and `next_sibling()` walk
//! down from the root (and along the parent's children), so a walker that
//! asks for them at every node, or climbs from every test to the top of
//! the file, does quadratic or cubic work on a deeply nested or very wide
//! file. The walkers now read parent and sibling links built once per file,
//! memoize what every node inherits from its ancestors, and work out per
//! file (or per scope) what used to be worked out per test.
//!
//! Each case generates its input in the test, runs it at a size `n` and at
//! `4n`, and checks that the larger run takes less than twelve times as
//! long (a linear walker takes about four times; a quadratic one sixteen),
//! within a generous absolute bound. The sizes stay under the analyzer's
//! depth cap, so every run really analyses the file.
//!
//! Two inputs used to abort the whole process inside a grammar's external
//! scanner (a failed C `assert` when its state outgrew tree-sitter's 1 KB
//! buffer): Python indented hundreds of levels deep, and Ruby heredocs with
//! very long delimiters. Such files are now reported unanalysable before
//! they reach the parser, and the rest of the run goes on.

use codeproof::analyzer::{ScannedFile, analyze_repo, analyze_source};
use codeproof::config::CodeProofConfig;
use codeproof::language::Language;
use codeproof::model::FindingKind;
use std::path::Path;
use std::time::{Duration, Instant};

/// The most a larger run may take, in any profile.
fn limit() -> Duration {
    if cfg!(debug_assertions) {
        Duration::from_secs(300)
    } else {
        Duration::from_secs(30)
    }
}

fn timed(run: impl FnOnce()) -> Duration {
    let t = Instant::now();
    run();
    t.elapsed()
}

/// Runs `run` at `n` and at `4n` and checks the growth is not quadratic:
/// under twelve times as long (with a floor of 20 ms under the smaller run,
/// so timer noise on a fast run cannot fail it), and under [`limit`].
/// Linear work on a deep tree still takes 5-7.5 times as long at 4n (the
/// instruction count grows linearly; caches do not), and a slower CI runner
/// has measured 8.7; a quadratic walk takes 16 times as long or more (the
/// walks this file guards against measured 21-24 times, or hit the limit). Each
/// size is timed twice and the faster run kept, so a pause of the machine
/// (other tests run alongside) is not taken for growth. The second run of the
/// large size can only lower its time, so it is made only when the first took
/// too long: where that passes, it would pass, too.
fn scales(what: &str, n: usize, run: impl Fn(usize)) {
    // One measurement at a time: the tests of this file run in parallel,
    // and a small run timed alone against a large run timed beside three
    // others reads as growth (a CI runner has few cores).
    static TIMING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _alone = TIMING.lock().unwrap_or_else(|e| e.into_inner());
    // Warm up allocators and the grammar.
    run(n / 16 + 1);
    let time = |size: usize| timed(|| run(size));
    let small = time(n).min(time(n));
    let floor = small.max(Duration::from_millis(20));
    let mut large = time(4 * n);
    if large >= limit() || large >= floor * 12 {
        large = large.min(time(4 * n));
    }
    eprintln!("{what}: n={n} {small:?}, 4n={} {large:?}", 4 * n);
    assert!(
        large < limit(),
        "{what}: {large:?} at {} (limit {:?})",
        4 * n,
        limit()
    );
    assert!(
        large < floor * 12,
        "{what}: {small:?} at n={n} but {large:?} at 4n: super-linear growth"
    );
}

/// Analyses one file as `scan` does (index included), from a fresh
/// directory.
fn scan_one(rel: &str, text: &str) -> Vec<codeproof::model::FileAnalysis> {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), rel, text);
    let (_, analyses) = analyze_repo(dir.path(), &CodeProofConfig::default()).unwrap();
    analyses
}

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// Scans `rel` with the text `make(n)` and checks it was analysed.
fn scan_scales(what: &str, rel: &'static str, n: usize, make: impl Fn(usize) -> String) {
    scales(what, n, |n| {
        let a = scan_one(rel, &make(n));
        assert_eq!(a.len(), 1, "{what}: one file");
        assert_eq!(a[0].unanalyzed, None, "{what} at {n}: analysed");
    });
}

// ---------------------------------------------------------------------------
// Deep nesting: per-node climbs (regressions found in review).
// ---------------------------------------------------------------------------

#[cfg(feature = "lang-kotlin")]
// @req(CP-66)
#[test]
fn kotlin_long_plus_chain_in_an_assertion_is_linear() {
    scan_scales("kotlin + chain", "src/test/kotlin/TTest.kt", 10_000, |n| {
        format!(
            "class TTest {{ @Test fun t() {{ assertEquals(1, {}) }} }}\n",
            vec!["1"; n].join("+")
        )
    });
}

#[cfg(feature = "lang-kotlin")]
// @req(CP-66)
#[test]
fn kotlin_nested_kotest_contexts_are_linear() {
    scan_scales("kotest contexts", "src/test/kotlin/ASpec.kt", 4_000, |n| {
        format!(
            "class ASpec : FunSpec({{{} test(\"t\") {{ App.f() shouldBe 1 }} {}}})\n",
            "context(\"c\") {".repeat(n),
            "}".repeat(n)
        )
    });
}

#[cfg(feature = "lang-kotlin")]
// @req(CP-66)
#[test]
fn kotlin_nested_scopes_calls_and_chains_are_linear() {
    let test = |body: String| format!("class TTest {{ @Test fun t() {{ {body} }} }}\n");
    scan_scales("kotlin run {", "src/test/kotlin/TTest.kt", 4_000, |n| {
        test(format!(
            "{} assertEquals(1, f()) {}",
            "run {".repeat(n),
            "}".repeat(n)
        ))
    });
    scan_scales("kotlin if", "src/test/kotlin/TTest.kt", 4_000, |n| {
        test(format!(
            "{} assertEquals(1, f()) {}",
            "if (c) {".repeat(n),
            "}".repeat(n)
        ))
    });
    scan_scales("kotlin listOf(", "src/test/kotlin/TTest.kt", 4_000, |n| {
        test(format!(
            "val x = {}1{}; assertEquals(1, x)",
            "listOf(".repeat(n),
            ")".repeat(n)
        ))
    });
    scan_scales(
        "kotlin call chain",
        "src/test/kotlin/TTest.kt",
        4_000,
        |n| test(format!("assertEquals(1, f(){})", ".g()".repeat(n))),
    );
}

// @req(CP-66)
#[test]
fn rust_nested_functions_are_linear_in_scan_discover_and_index() {
    let make = |n: usize| {
        format!(
            "pub fn a() {{{} todo!() {}}}\n",
            "fn b() {".repeat(n),
            "}".repeat(n)
        )
    };
    scales("rust nested fns: scan and index", 2_500, |n| {
        let a = scan_one("src/lib.rs", &make(n));
        assert_eq!(a[0].unanalyzed, None);
    });
    scales("rust nested fns: discover", 2_500, |n| {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/lib.rs", &make(n));
        codeproof::discover::discover_requirements(dir.path(), &CodeProofConfig::default())
            .unwrap();
    });
}

// @req(CP-66)
#[test]
fn rust_nested_modules_with_tests_at_every_level_are_linear() {
    scan_scales("rust nested mods", "src/lib.rs", 1_500, |n| {
        format!(
            "pub fn f() -> i32 {{ 1 }}\n{}{}\n",
            "#[cfg(test)] mod m { use super::*; #[test] fn t() { assert_eq!(f(), 1); } ".repeat(n),
            "}".repeat(n)
        )
    });
}

/// Every test has a list of its own of what is around it. Written out in
/// full, 6,000 modules in one another gave 18 million names, and 900 KB of
/// source took 8.5 GB: the list ends at a bound, and says so.
// @req(CP-66)
#[test]
fn a_test_lists_a_bounded_number_of_the_modules_around_it() {
    let around = |n: usize| {
        let open: String = (0..n).map(|i| format!("mod m{i} {{ ")).collect();
        let text = format!(
            "#[cfg(test)] mod all {{ {open} #[test] fn t() {{ assert_eq!(f(), 1); }} {} }}",
            "}".repeat(n)
        );
        let a = scan_one("src/lib.rs", &text);
        assert_eq!(a[0].tests.len(), 1);
        a[0].tests[0].scope.clone()
    };
    // Any nesting a person writes is kept whole.
    let few = around(60);
    assert_eq!(few.len(), 61);
    assert_eq!((few[0].as_str(), few[60].as_str()), ("all", "m59"));
    // The innermost are kept, below a mark for the others.
    let many = around(1_000);
    assert_eq!(many.len(), 101);
    assert_eq!(
        (many[0].as_str(), many[1].as_str(), many[100].as_str()),
        ("\u{2026}", "m900", "m999")
    );
}

/// `n` comments that name a requirement each.
fn tag_lines(n: usize, comment: &str) -> String {
    (0..n)
        .map(|i| format!("{comment} @req(AB-{i})\n"))
        .collect()
}

/// A test takes over what is named above the class around it, which made
/// `n` requirements times `n` tests (45 s and 1.1 GB for 300 KB).
// @req(CP-66)
#[test]
fn many_requirements_above_a_class_of_many_tests_are_linear() {
    scan_scales("python tagged class", "tests/test_a.py", 1_500, |n| {
        let tests: String = (0..n)
            .map(|i| format!("    def test_{i}(self):\n        assert f({i}) == 1\n"))
            .collect();
        format!("{}class TestA:\n{tests}", tag_lines(n, "#"))
    });
}

// @req(CP-66)
#[test]
fn many_requirements_inside_one_test_are_linear() {
    scan_scales("rust tags in a test", "src/lib.rs", 4_000, |n| {
        format!(
            "pub fn f() -> i32 {{ 1 }}\n#[test]\nfn t() {{\n{} assert_eq!(f(), 1); }}\n",
            tag_lines(n, "//")
        )
    });
}

/// What a class names beyond the bound is not lost in silence: it is
/// reported as a requirement without a test. A test's own are all kept.
// @req(CP-66)
#[test]
fn requirements_past_the_bound_are_reported_as_without_a_test() {
    let class = |n: usize| {
        format!(
            "{}class TestA:\n    def test_a(self):\n        assert f() == 1\n",
            tag_lines(n, "#")
        )
    };
    let unbound = |text: &str| {
        let file = ScannedFile {
            abs_path: "tests/test_a.py".into(),
            rel_path: "tests/test_a.py".to_string(),
            language: Language::Python,
            source: text.to_string(),
        };
        let tests = analyze_source(&file.rel_path, file.language, text)
            .unwrap()
            .tests;
        let left = codeproof::analyzer::unbound_tags(&[file], &tests);
        (tests[0].requirement_ids.len(), left.len())
    };
    assert_eq!(unbound(&class(200)), (200, 0));
    assert_eq!(unbound(&class(230)), (200, 30));
    let own = format!(
        "{}def test_a():\n    assert f() == 1\n",
        tag_lines(230, "#")
    );
    assert_eq!(unbound(&own), (230, 0));
}

// @req(CP-66)
#[test]
fn rust_deep_blocks_generate_mutants_in_linear_time() {
    scales("rust nested blocks: mutants", 11_000, |n| {
        let source = format!(
            "pub fn f(c: bool) -> i32 {{ {} if c {{ 1 + 2 }} else {{ 3 }} {} }}\n",
            "{".repeat(n),
            "}".repeat(n)
        );
        let file = ScannedFile {
            abs_path: "src/lib.rs".into(),
            rel_path: "src/lib.rs".to_string(),
            language: Language::Rust,
            source,
        };
        let m = codeproof::mutation::operators::generate_mutants(&[file], None, 1, None);
        assert!(m.eligible_candidates > 0);
    });
}

/// The groups around an example are read for each group inside them: an
/// example more than 200 deep is not judged by data flow.
#[cfg(feature = "lang-ruby")]
// @req(CP-66)
#[test]
fn ruby_examples_at_every_level_are_linear() {
    scan_scales(
        "ruby examples at every level",
        "spec/a_spec.rb",
        1_000,
        |n| {
            let open: String = (0..n)
            .map(|i| {
                format!(
                    "describe 'd{i}' do\nlet(:a{i}) {{ Foo.new({i}) }}\nit 't' do\n expect(a{i}.v).to eq(1)\nend\n"
                )
            })
            .collect();
            format!("{open}{}", "end\n".repeat(n))
        },
    );
}

#[cfg(feature = "lang-ruby")]
// @req(CP-66)
#[test]
fn ruby_nested_describes_and_literals_are_linear() {
    scan_scales("ruby describes", "spec/a_spec.rb", 4_000, |n| {
        format!(
            "{}it 't' do\n expect(f).to eq(1)\nend\n{}",
            "describe 'd' do\n".repeat(n),
            "end\n".repeat(n)
        )
    });
    let test = |value: String| {
        format!(
            "describe 'x' do\n  it 't' do\n    y = {value}\n    expect(y).to eq(1)\n  end\nend\n"
        )
    };
    scan_scales("ruby nested arrays", "spec/t_spec.rb", 4_000, |n| {
        test(format!("{}1{}", "[".repeat(n), "]".repeat(n)))
    });
    // Each call's arguments were searched again for every enclosing call.
    scan_scales("ruby nested calls", "spec/t_spec.rb", 2_000, |n| {
        test(format!("{}App.prod{}", "f(".repeat(n), ")".repeat(n)))
    });
    scan_scales("ruby nested hashes", "spec/t_spec.rb", 2_000, |n| {
        test(format!("{}App.prod{}", "{a: ".repeat(n), "}".repeat(n)))
    });
}

#[cfg(feature = "lang-csharp")]
// @req(CP-66)
#[test]
fn csharp_nested_classes_are_linear() {
    scan_scales("c# nested classes", "tests/ATests.cs", 4_000, |n| {
        format!(
            "public class ATests {{{} [Fact] public void T() {{ Assert.Equal(1, App.F()); }} {}}}\n",
            "public class C {".repeat(n),
            "}".repeat(n)
        )
    });
}

// @req(CP-66)
#[test]
fn javascript_nested_describes_are_linear() {
    // Each test used to search every enclosing scope for a declaration
    // of the test function's name.
    scan_scales("js nested describes", "src/a.test.js", 1_000, |n| {
        format!(
            "{} it('t', () => {{ expect(f()).toBe(1); }}); {}\n",
            "describe('d', () => {".repeat(n),
            "});".repeat(n)
        )
    });
}

// ---------------------------------------------------------------------------
// Functions nested in functions: each body read once, not once per level.
// ---------------------------------------------------------------------------

// @req(CP-66)
#[test]
fn nested_javascript_and_typescript_functions_are_linear() {
    scan_scales("js nested functions", "src/a.js", 3_000, |n| {
        format!(
            "function a() {{{} assert(x); {}}}\nmodule.exports = {{ a }};\n",
            "function b() {".repeat(n),
            "}".repeat(n)
        )
    });
    scan_scales("ts nested functions", "src/a.ts", 3_000, |n| {
        format!(
            "export function a(): void {{{} check(x); {}}}\n",
            "function b(): void {".repeat(n),
            "}".repeat(n)
        )
    });
}

#[cfg(feature = "lang-kotlin")]
// @req(CP-66)
#[test]
fn nested_kotlin_functions_are_linear() {
    scan_scales(
        "kotlin nested functions",
        "src/main/kotlin/A.kt",
        3_000,
        |n| {
            format!(
                "fun a() {{{} TODO() {}}}\n",
                "fun b() {".repeat(n),
                "}".repeat(n)
            )
        },
    );
}

#[cfg(feature = "lang-ruby")]
// @req(CP-66)
#[test]
fn nested_ruby_methods_are_linear() {
    scan_scales("ruby nested methods", "lib/a.rb", 3_000, |n| {
        format!(
            "module M\n{}raise 'not implemented yet'\n{}end\n",
            "def a\n".repeat(n),
            "end\n".repeat(n)
        )
    });
}

// @req(CP-66)
#[test]
fn nested_java_anonymous_classes_are_linear() {
    scan_scales(
        "java anonymous classes",
        "src/main/java/A.java",
        3_000,
        |n| {
            format!(
                "class A {{ void a() {{ {}assert x; {} }} }}\n",
                "new Object() { void b() { ".repeat(n),
                "} };".repeat(n)
            )
        },
    );
}

// ---------------------------------------------------------------------------
// Tests at every level of a deep nest: the set-up a test starts from is
// extended scope by scope, not recomputed from the top for every test.
// ---------------------------------------------------------------------------

#[cfg(feature = "lang-kotlin")]
// @req(CP-66)
#[test]
fn kotlin_tests_at_every_level_of_nested_contexts_are_linear() {
    scan_scales(
        "kotest tests at every level",
        "src/test/kotlin/ASpec.kt",
        1_000,
        |n| {
            format!(
                "class ASpec : FunSpec({{{}{}}})\n",
                "context(\"c\") { val v = App.f(); test(\"t\") { v shouldBe 1 } ".repeat(n),
                "}".repeat(n)
            )
        },
    );
}

#[cfg(feature = "lang-csharp")]
// @req(CP-66)
#[test]
fn csharp_tests_at_every_level_of_nested_classes_are_linear() {
    scan_scales("c# tests at every level", "tests/ATests.cs", 1_000, |n| {
        format!(
            "public class ATests {{{}{}}}\n",
            "public class C { private int v = App.F(); [Fact] public void T() { Assert.Equal(1, v); } "
                .repeat(n),
            "}".repeat(n)
        )
    });
}

// ---------------------------------------------------------------------------
// Very wide files: per-file facts worked out once, not once per test.
// ---------------------------------------------------------------------------

// @req(CP-66)
#[test]
fn many_go_tests_in_one_file_are_linear() {
    scan_scales("go tests", "p/b_test.go", 2_000, |n| {
        let mut s = String::from("package p\nimport \"testing\"\n");
        for i in 0..n {
            s.push_str(&format!(
                "func TestT{i}(t *testing.T) {{ if f({i}) != 1 {{ t.Fatal(\"x\") }} }}\n"
            ));
        }
        s
    });
}

// @req(CP-66)
#[test]
fn many_testify_suite_methods_in_one_file_are_linear() {
    scan_scales("go suite methods", "p/b_test.go", 2_000, |n| {
        let mut s = String::from(
            "package p\nimport (\n\"testing\"\n\"github.com/stretchr/testify/suite\"\n)\n\
             type S struct { suite.Suite }\nfunc TestS(t *testing.T) { suite.Run(t, new(S)) }\n",
        );
        for i in 0..n {
            s.push_str(&format!(
                "func (s *S) TestT{i}() {{ s.Equal(1, f({i})) }}\n"
            ));
        }
        s
    });
}

// @req(CP-66)
#[test]
fn many_javascript_tests_in_one_describe_are_linear() {
    scan_scales("js tests in one describe", "src/c.spec.js", 2_000, |n| {
        let mut s = String::from("describe('d', () => {\n");
        for i in 0..n {
            s.push_str(&format!(
                "it('t{i}', () => {{ assert.equal(f({i}), 1); }});\n"
            ));
        }
        s.push_str("});\n");
        s
    });
}

// @req(CP-66)
#[test]
fn many_top_level_typescript_tests_are_linear() {
    scan_scales("ts top-level tests", "src/b.test.ts", 2_000, |n| {
        (0..n)
            .map(|i| format!("it('t{i}', () => {{ expect(f({i})).toBe(1); }});\n"))
            .collect()
    });
}

#[cfg(feature = "lang-kotlin")]
// @req(CP-66)
#[test]
fn many_kotlin_tests_with_stubs_are_linear() {
    // Every stub was checked against every test.
    scan_scales(
        "kotlin stubs and tests",
        "src/test/kotlin/ATest.kt",
        1_000,
        |n| {
            let mut s = String::from("class ATest {\nval m = mockk<Repo>()\n");
            for i in 0..n {
                s.push_str(&format!(
                "@Test fun t{i}() {{ every {{ m.f{i}() }} returns 1; assertEquals(1, App(m).g()) }}\n"
            ));
            }
            s.push_str("}\n");
            s
        },
    );
}

// ---------------------------------------------------------------------------
// Grammar scanners that abort the process: refused before parsing.
// ---------------------------------------------------------------------------

/// `def test_t():` and `levels` nested `with` blocks, the level-`i` one
/// indented `step * (i + 1)` spaces.
fn python_nest(levels: usize, step: usize) -> String {
    let mut s = String::from("def test_t():\n");
    for i in 0..levels {
        s.push_str(&" ".repeat(step * (i + 1)));
        s.push_str("with open(\"x\") as fh:\n");
    }
    s.push_str(&" ".repeat(step * (levels + 1)));
    s.push_str("assert f() == 1\n");
    s
}

// @req(CP-66)
#[test]
fn python_indented_past_the_scanner_state_is_unanalysable_and_the_run_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    // One extra space per level: 511 levels make tree-sitter-python's
    // scanner state overflow its buffer and abort the process.
    write(dir.path(), "tests/test_deep.py", &python_nest(511, 1));
    write(
        dir.path(),
        "tests/test_ok.py",
        "def test_ok():\n    assert g() == 2\n",
    );
    let (_, analyses) = analyze_repo(dir.path(), &CodeProofConfig::default()).unwrap();
    let deep = analyses
        .iter()
        .find(|a| a.path.ends_with("test_deep.py"))
        .unwrap();
    let reason = deep.unanalyzed.as_deref().expect("refused");
    assert!(reason.contains("indent"), "{reason}");
    let ok = analyses
        .iter()
        .find(|a| a.path.ends_with("test_ok.py"))
        .unwrap();
    assert_eq!(ok.unanalyzed, None);
    assert_eq!(ok.tests.len(), 1);
    // Tabs (8 columns each) and continuation lines are measured as the
    // scanner measures them.
    let tabs: String = (0..400)
        .map(|i| format!("{}if x:\n", "\t".repeat(i)))
        .collect::<String>()
        + &"\t".repeat(400)
        + "pass\n";
    let a = analyze_source("tests/test_tabs.py", Language::Python, &tabs).unwrap();
    assert!(a.unanalyzed.is_some());
}

// @req(CP-66)
#[test]
fn python_indented_as_deep_as_python_allows_is_still_analysed() {
    // 100 levels of four spaces: as deep as CPython itself parses.
    let a = analyze_source("tests/test_b.py", Language::Python, &python_nest(100, 4)).unwrap();
    assert_eq!(a.unanalyzed, None);
    assert_eq!(a.tests.len(), 1);
    // Indentation that comes and goes counts its distinct levels, not
    // its lines.
    let mut s = String::new();
    for i in 0..2_000 {
        s.push_str(&format!(
            "def test_{i}():\n    if x:\n        assert f() == 1\n"
        ));
    }
    let a = analyze_source("tests/test_many.py", Language::Python, &s).unwrap();
    assert_eq!(a.unanalyzed, None);
    assert_eq!(a.tests.len(), 2_000);
}

#[cfg(feature = "lang-ruby")]
// @req(CP-66)
#[test]
fn ruby_heredoc_delimiters_past_the_scanner_state_are_unanalysable() {
    // A 1,019-character delimiter fills tree-sitter-ruby's scanner state
    // to 1,025 bytes: the process aborted.
    let word = "A".repeat(1_019);
    let src = format!("x = <<{word}\nfoo\n{word}\n");
    let a = analyze_source("spec/h_spec.rb", Language::Ruby, &src).unwrap();
    let reason = a.unanalyzed.expect("refused");
    assert!(reason.contains("heredoc"), "{reason}");
    // Ordinary heredocs, and `<<` as an operator, are analysed.
    let src = "describe 'x' do\n  it 't' do\n    s = <<~EOS\n      hi #{App.name}\n    EOS\n    a = []\n    a << s\n    expect(a.size).to eq(1)\n  end\nend\n";
    let a = analyze_source("spec/ok_spec.rb", Language::Ruby, src).unwrap();
    assert_eq!(a.unanalyzed, None);
    assert_eq!(a.tests.len(), 1);
}

// ---------------------------------------------------------------------------
// Rust macro arguments: an escaped quote in a char literal.
// ---------------------------------------------------------------------------

// @req(CP-66)
#[test]
fn an_escaped_quote_char_literal_does_not_end_the_literal_early() {
    // `'\''` is one char literal. Ending it at the escaped quote made the
    // stray `'` pair with the `,` before `')'` as a char literal, so the `)`
    // inside `')'` closed the array and the next `,` split `assert!`'s first
    // argument, which then looked purely local (CP009).
    let src = "pub fn prod() -> usize { 3 }\n\
               #[cfg(test)]\nmod tests {\n    use super::*;\n\
               #[test]\n    fn t() { assert!(['\\'',')', ','].len() == prod(), \"m\"); }\n}\n";
    let a = analyze_source("src/lib.rs", Language::Rust, src).unwrap();
    assert_eq!(a.unanalyzed, None);
    assert_eq!(a.tests.len(), 1);
    let kinds: Vec<FindingKind> = a.findings.iter().map(|f| f.kind).collect();
    assert!(
        !kinds.contains(&FindingKind::DisconnectedAssertion),
        "{kinds:?}"
    );
}

// @req(CP-72)
#[test]
fn nested_fixtures_objects_and_redefinitions_are_linear() {
    // A function in a function call, in a call's arguments.
    scan_scales("javascript then(", "tests/t.test.ts", 2_000, |n| {
        format!(
            "it('a', () => {{ {}expect(f()).toBe(1){} }});\n",
            "p.then(() => ".repeat(n),
            ")".repeat(n)
        )
    });
    scan_scales("javascript member chain", "tests/t.test.ts", 4_000, |n| {
        format!("it('a', () => {{ expect(f()).to{}; }});\n", ".be".repeat(n))
    });
    scan_scales("javascript nested objects", "tests/t.test.ts", 2_000, |n| {
        format!(
            "const x = {}1{};\nit('a', () => {{ expect(f(x)).toBe(1); }});\n",
            "{ a: ".repeat(n),
            " }".repeat(n)
        )
    });
    scan_scales(
        "javascript nested fixtures",
        "tests/t.test.ts",
        2_000,
        |n| {
            format!(
                "import * as m from './m';\nconst x = {}1{};\nit('a', () => {{ expect(f(x)).toBe(1); }});\n",
                "{ a: async ({}, use) => { await use(".repeat(n),
                "); } }".repeat(n)
            )
        },
    );
    // Each of many tests looked for the same marks in the whole file.
    scan_scales(
        "javascript tests with a handler",
        "tests/t.test.ts",
        1_000,
        |n| {
            (0..n)
            .map(|i| {
                format!(
                    "it('a{i}', () => {{ try {{ f({i}); }} catch (e) {{ expect(e.code).toBe({i}); }} }});\n"
                )
            })
            .collect()
        },
    );
    scan_scales(
        "python nested keyword arguments",
        "tests/test_a.py",
        1_000,
        |n| {
            format!(
                "def test_a():\n    x = {}1{}\n    assert f(x) == 1\n",
                "g(a=b, c=".repeat(n),
                ")".repeat(n)
            )
        },
    );
    // A definition at every level, before the block that holds the next.
    scan_scales("ruby redefinitions", "spec/a_spec.rb", 2_000, |n| {
        format!(
            "{}it 't' do\n expect(f).to eq(1)\nend\n{}",
            "def test_a\nend\nx = describe 'd' do\n".repeat(n),
            "end\n".repeat(n)
        )
    });
}
