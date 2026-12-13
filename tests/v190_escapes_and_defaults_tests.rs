//! v0.19: values that production code can change are not local constants
//! (Go and Python escape analysis), and deliberate defaults are not
//! placeholders (Java overrides and refusals, overridden Python bases).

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

// @req(CP-46)
#[test]
fn go_locals_set_through_pointers_or_closures_are_not_constants() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "go.mod", "module example.com/m\n\ngo 1.22\n");
    write(
        root,
        "cli/cli.go",
        "package cli\n\ntype Flags struct{}\n\nfunc (f *Flags) IntVar(p *int, name string, def int) { *p = def }\n\nfunc Run(fn func()) { fn() }\n",
    );
    write(
        root,
        "cli/cli_test.go",
        "package cli\n\nimport \"testing\"\n\nfunc TestPointer(t *testing.T) {\n\tvar viaPointer int\n\tf := &Flags{}\n\tf.IntVar(&viaPointer, \"n\", 7)\n\tif viaPointer != 7 {\n\t\tt.Errorf(\"got %d\", viaPointer)\n\t}\n}\n\nfunc TestClosure(t *testing.T) {\n\tcalled := false\n\tRun(func() { called = true })\n\tif called != true {\n\t\tt.Errorf(\"not called\")\n\t}\n}\n\nfunc TestConstant(t *testing.T) {\n\tplain := 7\n\tif plain != 7 {\n\t\tt.Errorf(\"got %d\", plain)\n\t}\n}\n",
    );

    let found = flagged(root, FindingKind::DisconnectedAssertion);
    let file = "cli/cli_test.go";
    assert!(
        !mentions(&found, file, "TestPointer"),
        "a local passed by address may be set by production code: {found:?}"
    );
    assert!(
        !mentions(&found, file, "TestClosure"),
        "a local assigned in a closure may be set by production code: {found:?}"
    );
    assert!(
        mentions(&found, file, "TestConstant"),
        "positive control: a plain constant is still disconnected: {found:?}"
    );
}

// @req(CP-46)
#[test]
fn python_locals_changed_by_callbacks_loops_or_in_place_are_tracked() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "app/core.py",
        "class App:\n    def __init__(self):\n        self.handlers = []\n\n    def on_teardown(self, f):\n        self.handlers.append(f)\n        return f\n\n\ndef session():\n    return {}\n\n\ndef items():\n    return [1, 2]\n",
    );
    write(
        root,
        "tests/test_core.py",
        "from app.core import App, session, items\n\n\ndef test_callback_appends():\n    seen = []\n    app = App()\n\n    @app.on_teardown\n    def cleanup(exc):\n        seen.append(exc)\n\n    assert seen == [None]\n\n\ndef test_filled_in_loop():\n    found = {}\n    for i in items():\n        found[i] = i\n    assert found[1] == 1\n\n\ndef test_attribute_of_production_object():\n    s = session()\n    s.cookies = {}\n    s.cookies[\"foo\"] = \"bar\"\n    assert s.cookies[\"foo\"] == \"bar\"\n\n\ndef test_local_list():\n    local = []\n    local.append(1)\n    assert local == [1]\n",
    );

    let found = flagged(root, FindingKind::DisconnectedAssertion);
    let file = "tests/test_core.py";
    assert!(
        !mentions(&found, file, "test_callback_appends"),
        "a list appended to in a callback may hold production values: {found:?}"
    );
    assert!(
        !mentions(&found, file, "test_filled_in_loop"),
        "a dict filled in a loop over production values is not constant: {found:?}"
    );
    assert!(
        !mentions(&found, file, "test_attribute_of_production_object"),
        "assigning to an attribute keeps the object's production origin: {found:?}"
    );
    assert!(
        mentions(&found, file, "test_local_list"),
        "positive control: a list of literals built in place is still constant: {found:?}"
    );
}

// @req(CP-46)
#[test]
fn java_overrides_and_explained_refusals_are_not_placeholders() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "src/main/java/com/example/Element.java",
        "package com.example;\npublic class Element {\n  public boolean getAsBoolean() {\n    throw new UnsupportedOperationException(getClass().getSimpleName());\n  }\n  public int stub() {\n    throw new UnsupportedOperationException();\n  }\n  public int later() {\n    throw new UnsupportedOperationException(\"Not implemented yet\");\n  }\n  public void hollow() {}\n}\n",
    );
    write(
        root,
        "src/main/java/com/example/TreeWriter.java",
        "package com.example;\npublic class TreeWriter extends java.io.Writer {\n  @Override\n  public void flush() {}\n  @Override\n  public void write(char[] b, int o, int l) {\n    throw new UnsupportedOperationException();\n  }\n  @Override\n  public void close() {}\n}\n",
    );

    let found = flagged(root, FindingKind::PlaceholderImpl);
    let element = "src/main/java/com/example/Element.java";
    let writer = "src/main/java/com/example/TreeWriter.java";
    assert!(
        !mentions(&found, element, "getAsBoolean"),
        "a refusal that says why is deliberate: {found:?}"
    );
    assert!(
        mentions(&found, element, "`stub`"),
        "positive control: a bare UnsupportedOperationException is a stub: {found:?}"
    );
    assert!(
        mentions(&found, element, "`later`"),
        "positive control: a placeholder message is a placeholder: {found:?}"
    );
    assert!(
        mentions(&found, element, "`hollow`"),
        "positive control: an empty non-override body is a placeholder: {found:?}"
    );
    assert!(
        !found.iter().any(|(f, _)| f == writer),
        "an override's empty body or refusal is deliberate: {found:?}"
    );
}

// @req(CP-46)
#[test]
fn python_base_methods_overridden_in_the_repository_are_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "pkg/provider.py",
        "class JSONProvider:\n    def dumps(self, obj):\n        raise NotImplementedError\n\n    def loads(self, s):\n        raise NotImplementedError\n",
    );
    write(
        root,
        "pkg/default.py",
        "from pkg.provider import JSONProvider\n\n\nclass Base(JSONProvider):\n    pass\n\n\nclass DefaultJSONProvider(Base):\n    def dumps(self, obj):\n        return str(obj)\n",
    );

    let found = flagged(root, FindingKind::PlaceholderImpl);
    let file = "pkg/provider.py";
    assert!(
        !mentions(&found, file, "`dumps`"),
        "a base method a (grand)subclass overrides is a default: {found:?}"
    );
    assert!(
        mentions(&found, file, "`loads`"),
        "positive control: a base method nothing overrides is a placeholder: {found:?}"
    );
}
