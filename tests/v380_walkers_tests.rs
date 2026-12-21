//! v0.38.0: the syntax-tree walkers are iterative (CP-66).
//!
//! A file nested more than 50,000 levels deep is analysed on an ordinary
//! 8 MB thread stack: the walkers keep their own heap stacks, so the depth
//! of a syntax tree never grows the call stack. Each fixture below is
//! checked to really be that deep, and its findings and tests must be the
//! ones the same file gives with the nesting one level deep.

use codeproof::analyzer::{
    ANALYSIS_STACK, MAX_TREE_DEPTH, ScannedFile, analyze_front_end, analyze_source_on_this_thread,
    parse_guarded, tree_depth,
};
use codeproof::language::Language;
use codeproof::model::FileAnalysis;
use std::path::Path;

/// The depth every deep fixture must exceed.
const DEEP: usize = 50_000;
/// The depth the fixtures aim for (above [`DEEP`], below the cap).
const TARGET: usize = 60_000;
const STACK: usize = 8 << 20;

/// Runs `f` on a fresh thread with an 8 MB stack. A walker that recursed
/// over the tree would overflow it and abort the test binary.
fn on_8mb<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(f)
        .expect("spawn an 8 MB thread")
        .join()
        .expect("the analysis thread panicked")
}

/// One fixture: a path (which decides test or production code) and a
/// template whose `NEST` is replaced by a nested expression.
struct Fixture {
    path: &'static str,
    template: &'static str,
    open: &'static str,
    close: &'static str,
    /// What the innermost expression is.
    inner: &'static str,
}

impl Fixture {
    fn language(&self) -> Language {
        Language::from_path(Path::new(self.path)).expect("a supported language")
    }

    fn with_nesting(&self, n: usize) -> String {
        let nest = format!(
            "{}{}{}",
            self.open.repeat(n),
            self.inner,
            self.close.repeat(n)
        );
        self.template.replace("NEST", &nest)
    }

    fn depth_at(&self, n: usize) -> usize {
        let tree = parse_guarded(self.language(), &self.with_nesting(n))
            .unwrap_or_else(|e| panic!("{}: {e}", self.path));
        tree_depth(tree.root_node(), usize::MAX)
    }

    /// The source nested deep enough for a tree depth of about
    /// [`TARGET`], checked to exceed [`DEEP`] and to stay under the cap.
    fn deep_source(&self) -> String {
        let (d1, d2) = (self.depth_at(1_000), self.depth_at(2_000));
        let per = (d2 - d1) as f64 / 1_000.0;
        assert!(per >= 1.0, "{}: {per} levels per bracket", self.path);
        let base = d1 as f64 - per * 1_000.0;
        let n = ((TARGET as f64 - base) / per).ceil() as usize;
        let src = self.with_nesting(n);
        let tree = parse_guarded(self.language(), &src).unwrap();
        let depth = tree_depth(tree.root_node(), usize::MAX);
        assert!(
            depth > DEEP && depth <= MAX_TREE_DEPTH,
            "{}: depth {depth}",
            self.path
        );
        src
    }
}

fn fx(
    path: &'static str,
    template: &'static str,
    open: &'static str,
    close: &'static str,
) -> Fixture {
    Fixture {
        path,
        template,
        open,
        close,
        inner: "1",
    }
}

/// A test file and a production file per language front end. The nesting
/// sits in a test body and in a production body, before the statement
/// that gives the expected finding, so the walkers must pass through it.
fn fixtures() -> Vec<Fixture> {
    let js_test = "test(\"deep\", () => {\n  const x = NEST;\n  expect(x).toBe(1);\n});\n";
    let js_prod = "function deep() {\n  const x = NEST;\n  try { x(); } catch (e) {}\n}\n";
    vec![
        fx(
            "tests/deep.rs",
            "#[test]\nfn deep_test() {\n    let x = NEST;\n    assert_eq!(x, 1);\n}\n",
            "(",
            ")",
        ),
        fx(
            "src/deep.rs",
            "pub fn deep() -> i32 {\n    let x = NEST;\n    todo!()\n}\n",
            "(",
            ")",
        ),
        fx(
            "tests/test_deep.py",
            "def test_deep():\n    x = NEST\n    assert x == 1\n",
            "(",
            ")",
        ),
        fx(
            "src/deep.py",
            "def deep():\n    x = NEST\n    try:\n        x()\n    except ValueError:\n        pass\n",
            "(",
            ")",
        ),
        fx("tests/deep.test.js", js_test, "[", "]"),
        fx("src/deep.js", js_prod, "[", "]"),
        fx("tests/deep.test.ts", js_test, "[", "]"),
        fx("src/deep.ts", js_prod, "[", "]"),
        fx("tests/deep.test.tsx", js_test, "[", "]"),
        fx("src/deep.tsx", js_prod, "[", "]"),
        fx(
            "deep_test.go",
            "package deep\n\nimport \"testing\"\n\nfunc TestDeep(t *testing.T) {\n\tx := NEST\n\tif x != 1 {\n\t\tt.Fatal(\"x\")\n\t}\n}\n",
            "(",
            ")",
        ),
        fx(
            "deep.go",
            "package deep\n\nfunc Deep() int {\n\tx := NEST\n\tif err != nil {\n\t}\n\treturn x\n}\n",
            "(",
            ")",
        ),
        fx(
            "src/test/java/DeepTest.java",
            "class DeepTest {\n    @Test\n    void deep() {\n        int x = NEST;\n        assertEquals(1, x);\n    }\n}\n",
            "(",
            ")",
        ),
        fx(
            "src/main/java/Deep.java",
            "class Deep {\n    int deep() {\n        int x = NEST;\n        try { run(); } catch (Exception e) {}\n        return x;\n    }\n}\n",
            "(",
            ")",
        ),
        fx(
            "src/test/kotlin/DeepTest.kt",
            "class DeepTest {\n    @Test\n    fun deep() {\n        val x = NEST\n        assertEquals(1, x)\n    }\n}\n",
            "(",
            ")",
        ),
        fx(
            "src/main/kotlin/Deep.kt",
            "fun deep(): Int {\n    val x = NEST\n    TODO()\n}\n",
            "(",
            ")",
        ),
        fx(
            "tests/DeepTests.cs",
            "public class DeepTests {\n    [Fact]\n    public void Deep() {\n        var x = NEST;\n        Assert.Equal(1, x);\n    }\n}\n",
            "(",
            ")",
        ),
        fx(
            "src/Deep.cs",
            "public class Deep {\n    public int Run() {\n        var x = NEST;\n        try { Go(); } catch (Exception e) { }\n        return x;\n    }\n}\n",
            "(",
            ")",
        ),
        fx(
            "spec/deep_spec.rb",
            "describe \"deep\" do\n  it \"nests\" do\n    x = NEST\n    expect(x).to eq(1)\n  end\nend\n",
            "(",
            ")",
        ),
        fx(
            "lib/deep.rb",
            "def deep\n  x = NEST\n  raise \"TODO\"\nend\n",
            "(",
            ")",
        ),
        // A 60,000-link member chain as the callee of a call
        // (`test.concurrent.concurrent…(…)`): the declaration classifier reads it link by
        // link.
        Fixture {
            path: "tests/chain.test.js",
            template: "NEST(\"chain\", () => {\n  expect(1).toBe(1);\n});\n",
            open: "",
            close: ".concurrent",
            inner: "test",
        },
    ]
}

/// What a file's analysis says, without the parts that may quote the
/// nested text.
fn summary(a: &FileAnalysis) -> (Vec<String>, Vec<String>) {
    let findings = a
        .findings
        .iter()
        .map(|f| format!("{:?} {} {}", f.kind, f.line, f.symbol))
        .collect();
    let tests = a
        .tests
        .iter()
        .map(|t| format!("{} {} {} {:?}", t.name, t.assertions, t.skipped, t.kind))
        .collect();
    (findings, tests)
}

fn assert_front_end_is_iterative(f: Fixture) {
    let shallow = analyze_front_end(f.path, f.language(), &f.with_nesting(1));
    assert_eq!(shallow.unanalyzed, None, "{}", f.path);
    let want = summary(&shallow);
    let is_test = f.path.contains("test") || f.path.contains("spec");
    if is_test {
        assert_eq!(want.1.len(), 1, "{}: {want:?}", f.path);
    } else {
        assert!(!want.0.is_empty(), "{}: no production finding", f.path);
    }
    let src = f.deep_source();
    let (path, lang) = (f.path, f.language());
    let deep = on_8mb(move || analyze_front_end(path, lang, &src));
    assert_eq!(deep.unanalyzed, None, "{path}");
    assert_eq!(summary(&deep), want, "{path}");
}

// @req(CP-66)
#[test]
fn every_front_end_walks_a_50k_deep_file_on_an_8mb_stack() {
    for f in fixtures() {
        assert_front_end_is_iterative(f);
    }
}

// @req(CP-66)
#[test]
fn the_fixtures_cover_every_language() {
    let langs: std::collections::BTreeSet<String> = fixtures()
        .iter()
        .map(|f| format!("{:?}", f.language()))
        .collect();
    assert_eq!(langs.len(), 10, "{langs:?}");
}

// @req(CP-66)
#[test]
fn the_analysis_stack_is_an_ordinary_8mb_and_the_cap_admits_100k_levels() {
    assert_eq!(ANALYSIS_STACK, 8 << 20);
    assert_eq!(MAX_TREE_DEPTH, 100_000);
    // Deeper than the cap is still refused, as unanalysable, not fatal.
    let src = format!("x = {}1{}\n", "(".repeat(110_000), ")".repeat(110_000));
    let why = on_8mb(move || parse_guarded(Language::Python, &src).unwrap_err());
    assert!(why.contains("too deeply nested"), "{why}");
}

// @req(CP-66)
#[test]
fn a_full_analysis_of_a_50k_deep_file_completes_on_an_8mb_stack() {
    for f in fixtures() {
        let shallow =
            analyze_source_on_this_thread(f.path, f.language(), &f.with_nesting(1)).unwrap();
        let src = f.deep_source();
        let (path, lang) = (f.path, f.language());
        let deep = on_8mb(move || analyze_source_on_this_thread(path, lang, &src).unwrap());
        assert_eq!(deep.unanalyzed, None, "{path}");
        assert_eq!(summary(&deep), summary(&shallow), "{path}");
    }
}

fn scanned(rel: &str, source: String) -> ScannedFile {
    ScannedFile {
        abs_path: rel.into(),
        rel_path: rel.to_string(),
        language: Language::from_path(Path::new(rel)).unwrap(),
        source,
    }
}

/// A production Rust function nested 60,000 levels deep around a
/// comparison, with two decision points after the nest.
fn deep_rust_function(n: usize) -> String {
    format!(
        "pub fn deep(a: i32, b: i32) -> bool {{\n    let x = {}a > b{};\n    if x && a < b {{ return true; }}\n    false\n}}\n",
        "(".repeat(n),
        ")".repeat(n)
    )
}

// @req(CP-66)
#[test]
fn metrics_and_mutants_walk_a_50k_deep_function_on_an_8mb_stack() {
    let shallow = vec![scanned("src/deep.rs", deep_rust_function(1))];
    let deep = vec![scanned("src/deep.rs", deep_rust_function(TARGET))];
    let tree = parse_guarded(Language::Rust, &deep[0].source).unwrap();
    assert!(tree_depth(tree.root_node(), usize::MAX) > DEEP);
    let run = |files: Vec<ScannedFile>| {
        on_8mb(move || {
            let m = codeproof::metrics::compute_quality_metrics(&files, &[], 1);
            let g = codeproof::mutation::operators::generate_mutants(&files, None, 100, None);
            let ops: Vec<String> = g
                .selected
                .iter()
                .map(|m| format!("{} {}", m.line, m.operator))
                .collect();
            (m.max_function_complexity, ops)
        })
    };
    let want = run(shallow);
    assert_eq!(want.0, 3, "1 + `if` + `&&`");
    assert!(want.1.len() >= 3, "{:?}", want.1);
    assert_eq!(run(deep), want);
}

// @req(CP-66)
#[test]
fn the_symbol_index_reads_50k_deep_patterns_and_use_trees_on_an_8mb_stack() {
    let n = TARGET;
    let cases: Vec<(Language, String)> = vec![
        (
            Language::Python,
            format!(
                "{}a{} = x\n{}a{} = y\n",
                "[".repeat(n),
                "]".repeat(n),
                "[".repeat(n),
                "]".repeat(n)
            ),
        ),
        (
            Language::JavaScript,
            format!(
                "const {}a{} = x;\nconst {}a{} = y;\n",
                "[".repeat(n),
                "]".repeat(n),
                "[".repeat(n),
                "]".repeat(n)
            ),
        ),
        (
            Language::Rust,
            format!(
                "fn f() {{ let {}a{} = x; let {}a{} = y; }}\n",
                "[".repeat(n),
                "]".repeat(n),
                "[".repeat(n),
                "]".repeat(n)
            ),
        ),
    ];
    for (lang, src) in cases {
        let rebound = on_8mb(move || {
            let tree = parse_guarded(lang, &src).unwrap();
            assert!(tree_depth(tree.root_node(), usize::MAX) > DEEP, "{lang:?}");
            codeproof::index::file_symbols(lang, tree.root_node(), &src).rebound
        });
        assert!(rebound.contains("a"), "{lang:?}: {rebound:?}");
    }
    // `use a::{b::{b::{…{leaf}…}}};`
    let k = TARGET / 2;
    let src = format!("use a::{}leaf{};\n", "{b::".repeat(k), "}".repeat(k));
    let imports = on_8mb(move || {
        let tree = parse_guarded(Language::Rust, &src).unwrap();
        assert!(tree_depth(tree.root_node(), usize::MAX) > DEEP);
        codeproof::index::file_symbols(Language::Rust, tree.root_node(), &src).imports
    });
    assert_eq!(imports.len(), 1, "{imports:?}");
    assert_eq!(imports[0].local, "leaf");
    assert!(imports[0].spec.starts_with("a::b::b::") && imports[0].spec.ends_with("::b::leaf"));
    assert_eq!(imports[0].spec.matches("::b").count(), k);
}

// @req(CP-66)
#[test]
fn scan_analyses_a_50k_deep_file_in_every_family() {
    for f in fixtures() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(f.path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, f.deep_source()).unwrap();
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["--color", "never", "scan", "--format", "json"])
            .arg(dir.path())
            .output()
            .unwrap();
        assert!(
            matches!(out.status.code(), Some(0 | 1)),
            "{}: {:?} {}",
            f.path,
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(
            v["unanalyzed"].as_array().is_none_or(|u| u.is_empty()),
            "{}: {}",
            f.path,
            v["unanalyzed"]
        );
    }
}

// @req(CP-66)
#[test]
fn a_hostile_cfg_attribute_nesting_is_bounded_not_recursed() {
    use codeproof::language::rust_cfg_is_test;
    // Real predicates keep their meaning.
    assert!(rust_cfg_is_test("#[cfg(all(test, any(test, test)))]"));
    assert!(!rust_cfg_is_test("#[cfg(not(test))]"));
    let nest = |n: usize| format!("#[cfg({}test{})]", "all(".repeat(n), ")".repeat(n));
    // Within the bound: still read.
    assert!(rust_cfg_is_test(&nest(60)));
    // Far past it, on an 8 MB stack: refused (not test-only), no overflow.
    let deep = nest(500_000);
    let r = std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(move || rust_cfg_is_test(&deep))
        .unwrap()
        .join()
        .expect("no stack overflow");
    assert!(!r);
}
