//! v0.17: test helpers resolved across a package (Go) or crate (Rust), not
//! only within one file.

use codeproof::dataflow::helpers::{Share, package_scope};
use codeproof::language::Language;
use codeproof::model::FindingKind;
use codeproof::verifier::scan_only;
use std::path::Path;

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// Findings of `kind` per (file, symbol).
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

// @req(CP-44)
#[test]
fn go_helpers_in_a_sibling_test_file_count_as_assertions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "go.mod", "module example.com/m\n\ngo 1.22\n");
    write(
        root,
        "calc/calc.go",
        "package calc\n\nfunc Add(a, b int) int { return a + b }\n\nfunc MustPositive(x int) {\n\tif x < 0 {\n\t\tpanic(\"negative\")\n\t}\n}\n",
    );
    write(
        root,
        "calc/helpers_test.go",
        "package calc\n\nimport \"testing\"\n\nfunc assertEq(t *testing.T, got, want int) {\n\tt.Helper()\n\tif got != want {\n\t\tt.Fatalf(\"got %d want %d\", got, want)\n\t}\n}\n\nfunc setup() {}\n",
    );
    write(
        root,
        "calc/calc_test.go",
        "package calc\n\nimport \"testing\"\n\nfunc TestAdd(t *testing.T) {\n\tsetup()\n\tassertEq(t, Add(1, 2), 3)\n}\n\n// A production function that panics is not an assertion helper.\nfunc TestOnlyCallsProduction(t *testing.T) {\n\tMustPositive(1)\n}\n",
    );
    // The same test in another package cannot see the helper.
    write(
        root,
        "other/other_test.go",
        "package other\n\nimport \"testing\"\n\nfunc Add(a, b int) int { return a + b }\n\nfunc TestAdd(t *testing.T) {\n\tassertEq(t, Add(1, 2), 3)\n}\n",
    );

    let found = flagged(root, FindingKind::AssertionlessTest);
    assert!(
        !mentions(&found, "calc/calc_test.go", "TestAdd"),
        "helper from helpers_test.go is an assertion: {found:?}"
    );
    assert!(
        mentions(&found, "calc/calc_test.go", "TestOnlyCallsProduction"),
        "a panicking production function is not a helper: {found:?}"
    );
    assert!(
        mentions(&found, "other/other_test.go", "TestAdd"),
        "helpers do not leak across packages: {found:?}"
    );
}

// @req(CP-44)
#[test]
fn rust_integration_test_helpers_and_crate_macros_are_shared() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "Cargo.toml",
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    write(
        root,
        "src/macros.rs",
        "macro_rules! assert_printed {\n    ($want:expr, $got:expr) => {\n        if $want != $got { panic!(\"outputs differ\") }\n    };\n}\n",
    );
    write(
        root,
        "src/validate.rs",
        "pub fn validate(x: i32) {\n    if x < 0 {\n        panic!(\"negative\");\n    }\n}\n",
    );
    write(
        root,
        "src/printer/mod.rs",
        "pub fn render(x: i32) -> String { x.to_string() }\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn renders() {\n        assert_printed!(\"3\", render(3));\n    }\n\n    #[test]\n    fn only_calls_a_panicking_function() {\n        crate::validate::validate(1);\n    }\n}\n",
    );
    write(
        root,
        "src/lib.rs",
        "#[macro_use]\nmod macros;\npub mod printer;\npub mod validate;\n",
    );
    write(
        root,
        "tests/util.rs",
        "pub fn check_render(got: String, want: &str) {\n    assert_eq!(got, want);\n}\n",
    );
    write(
        root,
        "tests/render.rs",
        "mod util;\n\n#[test]\nfn render_via_helper() {\n    util::check_render(demo::printer::render(4), \"4\");\n}\n",
    );

    let found = flagged(root, FindingKind::AssertionlessTest);
    assert!(
        !mentions(&found, "src/printer/mod.rs", "renders"),
        "a crate macro that panics is an assertion: {found:?}"
    );
    assert!(
        mentions(
            &found,
            "src/printer/mod.rs",
            "only_calls_a_panicking_function"
        ),
        "production functions are not shared as helpers: {found:?}"
    );
    assert!(
        !mentions(&found, "tests/render.rs", "render_via_helper"),
        "tests/util.rs helpers are shared across tests/: {found:?}"
    );
}

// @req(CP-44)
#[test]
fn package_scopes_follow_go_packages_and_rust_crates() {
    assert_eq!(
        package_scope(Language::Go, "pkg/cmd/a_test.go"),
        Some(("go:pkg/cmd".into(), Share::All))
    );
    assert_eq!(package_scope(Language::Go, "pkg/cmd/a.go"), None);
    assert_eq!(
        package_scope(Language::Rust, "tests/util/mod.rs"),
        Some(("rust-tests:tests".into(), Share::All))
    );
    assert_eq!(
        package_scope(Language::Rust, "crates/searcher/src/searcher/glue.rs"),
        Some(("rust:crates/searcher/src".into(), Share::Macros))
    );
    assert_eq!(
        package_scope(Language::Rust, "crates/searcher/src/testutil.rs"),
        Some(("rust:crates/searcher/src".into(), Share::All))
    );
    assert_eq!(
        package_scope(Language::Rust, "crates/a/tests/it.rs"),
        Some(("rust-tests:crates/a/tests".into(), Share::All))
    );
    // Since 0.18.0 Python has a scope too (one directory's test modules).
    assert_eq!(
        package_scope(Language::Python, "tests/test_a.py"),
        Some(("py:tests".into(), Share::All))
    );
}
