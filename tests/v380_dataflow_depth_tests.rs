//! v0.38.0: the data-flow rules (CP009, CP012, CP013) use no call stack in
//! proportion to the depth of the syntax tree (CP-66).
//!
//! Each case parses a file whose syntax tree is at least 50,000 levels
//! deep, where the deep part is code the data flow walks (an assertion's
//! operand, closures nested in a call), and runs the language's data-flow
//! entry point directly — past the analyzer's depth guard — on a thread
//! with an 8 MB stack. The operator, bracket and member chains are folded
//! on a work list, so their verdict is exact at any depth; what still
//! recurses is bounded (`MAX_EVAL_DEPTH`), and a test past the bound
//! abstains as a whole: it loses findings, never gains one.

use codeproof::analyzer::tree_depth;
use codeproof::dataflow;
use codeproof::language::Language;
use codeproof::model::{FileAnalysis, FindingKind};
use codeproof::walk::descendants;

/// The nesting every deep case reaches.
const DEEP: usize = 50_000;

/// The stack an analysis thread gets from v0.38 on.
const STACK: usize = 8 << 20;

use FindingKind::{DisconnectedAssertion as CP009, IgnoredProductionReturn as CP012};

/// Parses `src` and runs the data flow of `lang` over it on an 8 MB stack.
/// Returns the depth of the syntax tree and the findings, sorted.
fn flow(lang: Language, path: &'static str, src: String) -> (usize, Vec<FindingKind>) {
    std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(move || {
            let mut parser = tree_sitter::Parser::new();
            parser.set_language(&lang.ts_language()).unwrap();
            let tree = parser.parse(&src, None).expect("parses");
            let root = tree.root_node();
            let depth = tree_depth(root, usize::MAX);
            let mut out = FileAnalysis {
                path: path.to_string(),
                language: lang,
                is_test_file: true,
                findings: Vec::new(),
                tests: Vec::new(),
                suppressed_findings: 0,
                suppressing_lines: Vec::new(),
                unwaited: Vec::new(),
                unread_handlers: Vec::new(),
                rebound: Vec::new(),
                split_checks: Vec::new(),
                given: Vec::new(),
                by_keyword: Vec::new(),
                unsure_output: Vec::new(),
                unsure_main: None,
                unread_checks: Vec::new(),
                only_debug: Vec::new(),
                loose_tags: Vec::new(),
                unanalyzed: None,
            };
            run_language(lang, root, &src, path, &mut out);
            let mut kinds: Vec<FindingKind> = out.findings.iter().map(|f| f.kind).collect();
            kinds.sort_by_key(|k| format!("{k:?}"));
            (depth, kinds)
        })
        .unwrap()
        .join()
        .expect("the data flow finishes on an 8 MB stack")
}

fn run_language(
    lang: Language,
    root: tree_sitter::Node<'_>,
    src: &str,
    path: &str,
    out: &mut FileAnalysis,
) {
    match lang {
        Language::Rust => dataflow::analyze_rust_dataflow(root, src, path, out),
        Language::Python => dataflow::analyze_python_dataflow(root, src, path, out),
        Language::TypeScript | Language::Tsx | Language::JavaScript => {
            dataflow::analyze_ts_dataflow(root, src, path, out)
        }
        Language::Go => dataflow::analyze_go_dataflow(root, src, path, out),
        Language::Java => dataflow::analyze_java_dataflow(root, src, path, out),
        Language::Kotlin | Language::CSharp | Language::Ruby => {
            let tests = found_tests(lang, root, src);
            assert!(!tests.is_empty(), "the case declares a test");
            let h = dataflow::helpers::FileHelpers::default();
            match lang {
                Language::Kotlin => {
                    dataflow::analyze_kotlin_tests(root, src, path, &h, &tests, out)
                }
                Language::CSharp => {
                    dataflow::analyze_csharp_tests(root, src, path, &h, &tests, out)
                }
                _ => dataflow::analyze_ruby_tests(root, src, path, &h, &tests, out),
            }
        }
    }
}

/// The tests the Kotlin, C# and Ruby analyzers would hand to the data
/// flow: a function annotated `@Test`, a method annotated `[Fact]`, an
/// RSpec `it` block. Found without recursion.
fn found_tests<'t>(
    lang: Language,
    root: tree_sitter::Node<'t>,
    src: &str,
) -> Vec<dataflow::DfTest<'t>> {
    let text = |n: tree_sitter::Node<'_>| n.utf8_text(src.as_bytes()).unwrap_or("").to_string();
    let mut tests = Vec::new();
    for n in descendants(root) {
        let found = match (lang, n.kind()) {
            (Language::Kotlin, "function_declaration")
                if text(n).trim_start().starts_with("@Test") =>
            {
                let mut w = n.walk();
                let body = n.children(&mut w).find(|c| c.kind() == "function_body");
                body.map(|b| (n, b))
            }
            (Language::CSharp, "method_declaration")
                if text(n).trim_start().starts_with("[Fact]") =>
            {
                n.child_by_field_name("body").map(|b| (n, b))
            }
            (Language::Ruby, "call")
                if n.child_by_field_name("method")
                    .is_some_and(|m| text(m) == "it") =>
            {
                n.child_by_field_name("block")
                    .map(|b| (n, b.child_by_field_name("body").unwrap_or(b)))
            }
            _ => None,
        };
        if let Some((node, body)) = found {
            tests.push(dataflow::DfTest {
                name: "deep".to_string(),
                node,
                body,
                checked_outside: false,
            });
        }
    }
    tests
}

/// `(((…x…)))`, `n` brackets deep.
fn parens(n: usize, inner: &str) -> String {
    format!("{}{inner}{}", "(".repeat(n), ")".repeat(n))
}

/// Runs a deep case and checks its depth and findings.
fn deep(lang: Language, path: &'static str, src: String, want: &[FindingKind]) {
    let (depth, got) = flow(lang, path, src);
    assert!(
        depth >= DEEP,
        "{lang:?}: the case nests {depth} levels, want {DEEP}"
    );
    let mut want = want.to_vec();
    want.sort_by_key(|k| format!("{k:?}"));
    assert_eq!(got, want, "{lang:?}: findings of the deep case");
}

// ------------------------------------------------- deep assertion operands
//
// A local constant asserted through 50,000 brackets is still a constant:
// CP009 is found at any depth, because brackets are folded, not recursed.

// @req(CP-66)
#[test]
fn rust_deep_bracketed_constant_is_still_disconnected() {
    let src = format!(
        "use crate::shop::price;\n#[test]\nfn deep() {{\n    let x = 2;\n    assert_eq!({}, 2);\n}}\n",
        parens(DEEP, "x")
    );
    deep(Language::Rust, "tests/deep_test.rs", src, &[CP009]);
}

// @req(CP-66)
#[test]
fn python_deep_bracketed_constant_is_still_disconnected() {
    let src = format!(
        "from shop import price\n\ndef test_deep():\n    x = 2\n    assert {} == 2\n",
        parens(DEEP, "x")
    );
    deep(Language::Python, "tests/test_deep.py", src, &[CP009]);
}

// @req(CP-66)
#[test]
fn typescript_deep_array_constant_is_still_disconnected() {
    // `[[[…x…]]]`: brackets `await`/parentheses unwrapping would not fold.
    let src = format!(
        "import {{ price }} from \"../src/shop\";\ntest(\"deep\", () => {{\n  const x = 2;\n  expect({}x{}).toBe(2);\n}});\n",
        "[".repeat(DEEP),
        "]".repeat(DEEP)
    );
    deep(Language::TypeScript, "tests/deep.test.ts", src, &[CP009]);
}

// @req(CP-66)
#[test]
fn go_deep_bracketed_constant_is_still_disconnected() {
    let src = format!(
        "package shop\n\nimport \"testing\"\n\nfunc TestDeep(t *testing.T) {{\n\tx := 2\n\tif {} != 2 {{\n\t\tt.Fatal(\"x\")\n\t}}\n}}\n",
        parens(DEEP, "x")
    );
    deep(Language::Go, "shop/deep_test.go", src, &[CP009]);
}

// @req(CP-66)
#[test]
fn java_deep_bracketed_constant_is_still_disconnected() {
    let src = format!(
        "import org.junit.jupiter.api.Test;\nclass DeepTest {{\n  @Test\n  void deep() {{\n    int x = 2;\n    assertEquals({}, 2);\n  }}\n}}\n",
        parens(DEEP, "x")
    );
    deep(Language::Java, "src/test/java/DeepTest.java", src, &[CP009]);
}

// @req(CP-66)
#[cfg(feature = "lang-kotlin")]
#[test]
fn kotlin_deep_bracketed_constant_is_still_disconnected() {
    let src = format!(
        "import org.junit.jupiter.api.Test\nclass DeepTest {{\n    @Test\n    fun deep() {{\n        val x = 2\n        assertEquals({}, 2)\n    }}\n}}\n",
        parens(DEEP, "x")
    );
    deep(
        Language::Kotlin,
        "src/test/kotlin/DeepTest.kt",
        src,
        &[CP009],
    );
}

// @req(CP-66)
#[cfg(feature = "lang-csharp")]
#[test]
fn csharp_deep_bracketed_constant_is_still_disconnected() {
    let src = format!(
        "using Xunit;\npublic class DeepTests {{\n    [Fact]\n    public void Deep() {{\n        var x = 2;\n        Assert.Equal({}, 2);\n    }}\n}}\n",
        parens(DEEP, "x")
    );
    deep(Language::CSharp, "tests/DeepTests.cs", src, &[CP009]);
}

// @req(CP-66)
#[cfg(feature = "lang-ruby")]
#[test]
fn ruby_deep_bracketed_constant_is_still_disconnected() {
    let src = format!(
        "RSpec.describe \"deep\" do\n  it \"is deep\" do\n    x = 2\n    expect({}).to eq(2)\n  end\nend\n",
        parens(DEEP, "x")
    );
    deep(Language::Ruby, "spec/deep_spec.rb", src, &[CP009]);
}

// ------------------------------------- a local written deep in closures
//
// The collectors of written and escaped locals are iterative and never
// bounded: a write 50,000 levels down still makes the local unknown, so
// asserting it raises no CP009. The control writes another local, and the
// constant is reported: the deep write is what keeps the test clean.

/// Each case: (language, path, source with `{W}` for the written local).
fn written_deep_cases() -> Vec<(Language, &'static str, String)> {
    let mut cases = vec![
        (
            Language::Rust,
            "tests/deep_test.rs",
            format!(
                "use crate::shop::run;\n#[test]\nfn deep() {{\n    let mut x = 2;\n    let mut y = 0;\n    run({}{{ {{W}} = 3; }});\n    assert_eq!(x, 2);\n}}\n",
                "|| ".repeat(DEEP)
            ),
        ),
        (
            Language::Python,
            "tests/test_deep.py",
            format!(
                "from shop import run\n\ndef test_deep():\n    x = [2]\n    y = []\n    run({}{{W}}.append(3))\n    assert x == [2]\n",
                "lambda: ".repeat(DEEP)
            ),
        ),
        (
            Language::JavaScript,
            "tests/deep.test.js",
            format!(
                "test(\"deep\", () => {{\n  let x = 2;\n  let y = 0;\n  later({}{{ {{W}} = 3; }});\n  expect(x).toBe(2);\n}});\n",
                "() => ".repeat(DEEP)
            ),
        ),
        (
            Language::Go,
            "shop/deep_test.go",
            format!(
                "package shop\n\nimport \"testing\"\n\nfunc TestDeep(t *testing.T) {{\n\tx := 2\n\ty := 0\n\trun({}func() {{ {{W}} = 3 }}{})\n\tif x != 2 {{\n\t\tt.Fatal(\"x\")\n\t}}\n}}\n",
                "func() { run(".repeat(DEEP / 6),
                ") }".repeat(DEEP / 6)
            ),
        ),
        (
            Language::Java,
            "src/test/java/DeepTest.java",
            format!(
                "import org.junit.jupiter.api.Test;\nclass DeepTest {{\n  @Test\n  void deep() {{\n    int x = 2;\n    int y = 0;\n    later({}{{ {{W}}++; }});\n    assertEquals(x, 2);\n  }}\n}}\n",
                "() -> ".repeat(DEEP)
            ),
        ),
    ];
    if cfg!(feature = "lang-kotlin") {
        cases.push((
            Language::Kotlin,
            "src/test/kotlin/DeepTest.kt",
            format!(
                "import org.junit.jupiter.api.Test\nclass DeepTest {{\n    @Test\n    fun deep() {{\n        var x = 2\n        var y = 0\n        {}{{W}} = 3{}\n        assertEquals(x, 2)\n    }}\n}}\n",
                "later { ".repeat(DEEP / 2),
                " }".repeat(DEEP / 2)
            ),
        ));
    }
    if cfg!(feature = "lang-csharp") {
        cases.push((
            Language::CSharp,
            "tests/DeepTests.cs",
            format!(
                "using Xunit;\npublic class DeepTests {{\n    [Fact]\n    public void Deep() {{\n        var x = 2;\n        var y = 0;\n        Later({}{{ {{W}} = 3; }});\n        Assert.Equal(x, 2);\n    }}\n}}\n",
                "() => ".repeat(DEEP)
            ),
        ));
    }
    if cfg!(feature = "lang-ruby") {
        cases.push((
            Language::Ruby,
            "spec/deep_spec.rb",
            format!(
                "RSpec.describe \"deep\" do\n  it \"is deep\" do\n    x = 2\n    y = 0\n    {}{{W}} = 3{}\n    expect(x).to eq(2)\n  end\nend\n",
                "later { ".repeat(DEEP / 2),
                " }".repeat(DEEP / 2)
            ),
        ));
    }
    cases
}

// @req(CP-66)
#[test]
fn a_local_written_deep_in_closures_is_seen_as_written_in_every_language() {
    for (lang, path, src) in written_deep_cases() {
        // `x` written 50,000 levels down: unknown, nothing to report.
        let (depth, got) = flow(lang, path, src.replace("{W}", "x"));
        assert!(depth >= DEEP, "{lang:?}: the case nests {depth} levels");
        assert!(
            !got.contains(&CP009),
            "{lang:?}: a local written in a deep closure is not a constant: {got:?}"
        );
        // Control: the deep closure writes `y`; `x` is a constant.
        let (_, got) = flow(lang, path, src.replace("{W}", "y"));
        assert!(
            got.contains(&CP009),
            "{lang:?}: the unwritten constant is still reported: {got:?}"
        );
    }
}

// ------------------------------------------------ the bound abstains
//
// A receiver whose value is transformed (`x.to_string()`) is evaluated by
// recursion, within `MAX_EVAL_DEPTH`. At a realistic depth the verdict is
// the unbounded one; past the bound the whole test abstains: no finding at
// all, never a different one.

fn rust_chain(n: usize) -> String {
    format!(
        "use crate::shop::price;\n#[test]\nfn chain() {{\n    let x = 2;\n    price(1);\n    let y = x{};\n    assert_eq!(y.len(), 1);\n}}\n",
        ".to_string()".repeat(n)
    )
}

// @req(CP-66)
#[test]
fn a_realistic_receiver_chain_is_judged_as_without_a_bound() {
    // 150 links, under the bound: the constant is reported, and so is the
    // discarded production call (every assertion is a constant).
    let (_, got) = flow(Language::Rust, "tests/chain_test.rs", rust_chain(150));
    assert_eq!(got, vec![CP009, CP012]);
}

// @req(CP-66)
#[test]
fn a_receiver_chain_past_the_bound_abstains_without_a_finding() {
    let (depth, got) = flow(Language::Rust, "tests/chain_test.rs", rust_chain(DEEP / 2));
    assert!(depth >= DEEP, "the chain nests {depth} levels");
    // Unbounded, this would be CP009 + CP012. Past the bound the test is
    // not judged; were the receiver merely "unknown", CP012 would vanish
    // and CP009 too — but a partial verdict is never reported.
    assert!(got.is_empty(), "past the bound the test abstains: {got:?}");
}

/// A Python test whose only assertion sits `levels` blocks deep, after a
/// discarded production call.
fn python_nested(levels: usize, assertion: &str) -> String {
    let mut src = String::from("from shop import price\n\ndef test_nested():\n    price(1)\n");
    for i in 0..levels {
        src.push_str(&"    ".repeat(i + 1));
        src.push_str("if ready():\n");
    }
    src.push_str(&"    ".repeat(levels + 1));
    src.push_str(assertion);
    src.push('\n');
    src
}

// @req(CP-66)
#[test]
fn statements_past_the_bound_never_hide_an_assertion_into_a_finding() {
    // The assertion checks production code: the discarded call is fine.
    // A walk that stopped at the bound would miss the assertion and report
    // CP012 on `price(1)`; the test abstains instead.
    for levels in [5, 120, 250] {
        let (_, got) = flow(
            Language::Python,
            "tests/test_nested.py",
            python_nested(levels, "assert price(2) == 3"),
        );
        assert!(got.is_empty(), "{levels} blocks deep: {got:?}");
    }
    // A constant assertion: reported within the bound, abstained past it.
    let (_, got) = flow(
        Language::Python,
        "tests/test_nested.py",
        python_nested(120, "assert 2 == 3"),
    );
    assert_eq!(got, vec![CP009, CP012], "120 blocks deep");
    let (_, got) = flow(
        Language::Python,
        "tests/test_nested.py",
        python_nested(250, "assert 2 == 3"),
    );
    assert!(got.is_empty(), "250 blocks deep abstains: {got:?}");
}

// @req(CP-66)
#[test]
fn deep_blocks_complete_on_a_small_stack_in_every_statement_walk() {
    // Blocks nested 50,000 deep go through each language's statement walk
    // (bounded): it abstains, and returns.
    let block = |open: &str, close: &str| format!("{}{}", open.repeat(DEEP), close.repeat(DEEP));
    let cases = vec![
        (
            Language::Go,
            "shop/deep_test.go",
            format!(
                "package shop\n\nimport \"testing\"\n\nfunc TestDeep(t *testing.T) {{\n\tx := 2\n\t{}\n\tif x != 2 {{\n\t\tt.Fatal(\"x\")\n\t}}\n}}\n",
                block("{ ", "} ")
            ),
        ),
        (
            Language::Java,
            "src/test/java/DeepTest.java",
            format!(
                "import org.junit.jupiter.api.Test;\nclass DeepTest {{\n  @Test\n  void deep() {{\n    int x = 2;\n    {}\n    assertEquals(x, 3);\n  }}\n}}\n",
                block("{ ", "} ")
            ),
        ),
        (
            Language::TypeScript,
            "tests/deep.test.ts",
            format!(
                "test(\"deep\", () => {{\n  const x = 2;\n  {}\n  expect(x).toBe(3);\n}});\n",
                block("{ ", "} ")
            ),
        ),
    ];
    for (lang, path, src) in cases {
        let (depth, got) = flow(lang, path, src);
        assert!(depth >= DEEP, "{lang:?}: the case nests {depth} levels");
        assert!(
            got.is_empty(),
            "{lang:?}: past the bound the test abstains: {got:?}"
        );
    }
}
