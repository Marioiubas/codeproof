//! v0.20: fluent APIs. A call that returns only its receiver (Java methods
//! returning `this`, Rust `&mut Self` builders) or nothing (Go functions
//! declared anywhere in the repository) discards no return value, Truth's
//! `Expect` rule asserts, and a call whose lambda asserts is an assertion
//! carrier, not a discarded return.

use codeproof::model::FindingKind;
use codeproof::verifier::scan_only;
use std::path::Path;

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// Findings of `kind`, as (file, message).
fn flagged(root: &Path, kind: FindingKind) -> Vec<(String, String)> {
    scan_only(root, None)
        .unwrap()
        .findings
        .into_iter()
        .filter(|f| f.kind == kind)
        .map(|f| (f.file, f.message))
        .collect()
}

fn mentions(found: &[(String, String)], file: &str, needle: &str) -> bool {
    found.iter().any(|(f, m)| f == file && m.contains(needle))
}

// @req(CP-47)
#[test]
fn java_methods_returning_this_discard_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "src/main/java/w/Writer.java",
        "package w;\n\npublic class Writer {\n  private int depth;\n  public Writer beginArray() {\n    return open(1);\n  }\n  public Writer endArray() {\n    depth--;\n    return this;\n  }\n  private Writer open(int d) {\n    depth += d;\n    return this;\n  }\n  public Writer copy() {\n    return new Writer();\n  }\n  public int depth() {\n    return depth;\n  }\n}\n",
    );
    write(
        root,
        "src/test/java/w/WriterTest.java",
        "package w;\n\nimport org.junit.Test;\n\npublic class WriterTest {\n  @Test\n  public void nests() {\n    Writer w = new Writer();\n    w.beginArray();\n    w.endArray();\n    w.copy();\n  }\n}\n",
    );

    let found = flagged(root, FindingKind::IgnoredProductionReturn);
    let file = "src/test/java/w/WriterTest.java";
    assert!(
        !mentions(&found, file, "w.beginArray"),
        "returns `this` through another fluent method: {found:?}"
    );
    assert!(
        !mentions(&found, file, "w.endArray"),
        "returns `this`: {found:?}"
    );
    assert!(
        mentions(&found, file, "w.copy"),
        "positive control: a new object is a real return value: {found:?}"
    );
}

// @req(CP-47)
#[test]
fn rust_mut_self_builders_discard_nothing_but_owned_builders_do() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "Cargo.toml",
        "[package]\nname = \"b\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    write(
        root,
        "src/lib.rs",
        "pub struct Builder {\n    depth: usize,\n}\n\nimpl Builder {\n    pub fn new() -> Builder {\n        Builder { depth: 0 }\n    }\n    pub fn depth(&mut self, d: usize) -> &mut Builder {\n        self.depth = d;\n        self\n    }\n    pub fn reset(&mut self) -> &mut Self {\n        self.depth = 0;\n        self\n    }\n    pub fn with_depth(mut self, d: usize) -> Builder {\n        self.depth = d;\n        self\n    }\n    pub fn get(&self) -> usize {\n        self.depth\n    }\n}\n",
    );
    write(
        root,
        "tests/builder.rs",
        "use b::Builder;\n\n#[test]\nfn builds() {\n    let mut b = Builder::new();\n    b.depth(3);\n    b.reset();\n    let owned = Builder::new();\n    owned.with_depth(2);\n}\n",
    );

    let found = flagged(root, FindingKind::IgnoredProductionReturn);
    let file = "tests/builder.rs";
    assert!(
        !mentions(&found, file, "b.depth"),
        "`&mut Builder` hands back the receiver: {found:?}"
    );
    assert!(
        !mentions(&found, file, "b.reset"),
        "`&mut Self` hands back the receiver: {found:?}"
    );
    assert!(
        mentions(&found, file, "with_depth"),
        "positive control: an owned builder that is dropped is lost: {found:?}"
    );
}

// @req(CP-47)
#[test]
fn go_functions_declared_without_results_in_production_discard_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "go.mod", "module example.com/m\n\ngo 1.22\n");
    write(
        root,
        "opts/opts.go",
        "package opts\n\ntype Opts struct{ mode int }\n\nfunc (o *Opts) SetMode(m int) { o.mode = m }\n\nfunc (o *Opts) Mode() int { return o.mode }\n\nfunc (o *Opts) Clone() *Opts { c := *o; return &c }\n",
    );
    write(
        root,
        "opts/opts_test.go",
        "package opts\n\nimport \"testing\"\n\nfunc TestMode(t *testing.T) {\n\to := &Opts{}\n\to.SetMode(2)\n\to.Clone()\n}\n",
    );

    let found = flagged(root, FindingKind::IgnoredProductionReturn);
    let file = "opts/opts_test.go";
    assert!(
        !mentions(&found, file, "o.SetMode"),
        "declared with no result in a production file: {found:?}"
    );
    assert!(
        mentions(&found, file, "o.Clone"),
        "positive control: a result that is dropped: {found:?}"
    );
}

// @req(CP-47)
#[test]
fn truth_expect_rule_and_asserting_lambdas_are_assertions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "src/main/java/s/Svc.java",
        "package s;\n\nimport java.util.List;\n\npublic class Svc {\n  public int total() {\n    return 3;\n  }\n  public int size(int i) {\n    return i;\n  }\n  public List<Integer> items() {\n    return List.of(1);\n  }\n}\n",
    );
    write(
        root,
        "src/test/java/s/SvcTest.java",
        "package s;\n\nimport static org.junit.Assert.assertEquals;\nimport com.google.common.truth.Expect;\nimport org.junit.Rule;\nimport org.junit.Test;\n\npublic class SvcTest {\n  @Rule public final Expect expect = Expect.create();\n  private final Checker checker = new Checker();\n\n  @Test\n  public void viaExpect() {\n    Svc svc = new Svc();\n    expect.that(svc.total()).isEqualTo(3);\n  }\n\n  @Test\n  public void viaLambda() {\n    Svc svc = new Svc();\n    svc.items().forEach(i -> assertEquals(1, svc.size(i)));\n  }\n\n  @Test\n  public void viaOtherObject() {\n    Svc svc = new Svc();\n    checker.that(svc.total()).isEqualTo(3);\n  }\n}\n",
    );
    let file = "src/test/java/s/SvcTest.java";

    let assertionless = flagged(root, FindingKind::AssertionlessTest);
    assert!(
        !mentions(&assertionless, file, "viaExpect"),
        "`expect.that(...)` asserts: {assertionless:?}"
    );
    assert!(
        mentions(&assertionless, file, "viaOtherObject"),
        "positive control: `that` on another object is not an assertion: {assertionless:?}"
    );

    let ignored = flagged(root, FindingKind::IgnoredProductionReturn);
    assert!(
        !mentions(&ignored, file, "expect.that"),
        "an `Expect` chain is an assertion, not a discarded return: {ignored:?}"
    );
    assert!(
        !mentions(&ignored, file, "forEach"),
        "a call whose lambda asserts carries assertions: {ignored:?}"
    );
}
