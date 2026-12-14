//! v0.21: intent the code states. An empty handler that explains itself
//! (a comment, an `ignored` variable, an optional import) is not a
//! swallowed error; a default that the language or a docstring makes
//! deliberate (a Rust trait impl, a Python protocol method, a documented
//! no-op, an explained refusal) is not a placeholder; and a Rust local set
//! by a closure or through `&mut` is not a local constant.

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

fn in_file(found: &[(String, String)], file: &str) -> bool {
    found.iter().any(|(f, _)| f == file)
}

// @req(CP-48)
#[test]
fn explained_java_and_js_and_go_handlers_are_not_swallowed_errors() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "src/main/java/p/Parse.java",
        "package p;\n\npublic class Parse {\n  public long explained(String s) {\n    try {\n      return Long.parseLong(s);\n    } catch (NumberFormatException e) {\n      // Fall back to parse as a double below.\n    }\n    return (long) Double.parseDouble(s);\n  }\n  public long named(String s) {\n    try {\n      return Long.parseLong(s);\n    } catch (NumberFormatException ignored) {\n    }\n    return 0;\n  }\n  public long silent(String s) {\n    try {\n      return Long.parseLong(s);\n    } catch (NumberFormatException e) {\n    }\n    return 0;\n  }\n  public long todo(String s) {\n    try {\n      return Long.parseLong(s);\n    } catch (NumberFormatException e) {\n      // TODO handle this\n    }\n    return 0;\n  }\n}\n",
    );
    write(
        root,
        "lib/explained.js",
        "function load(s) {\n  try {\n    return JSON.parse(s);\n  } catch (e) {\n    // Not JSON: treat it as plain text below.\n  }\n  return s;\n}\nmodule.exports = { load };\n",
    );
    write(
        root,
        "lib/silent.js",
        "function load(s) {\n  try {\n    return JSON.parse(s);\n  } catch (e) {\n  }\n  return s;\n}\nmodule.exports = { load };\n",
    );
    write(root, "go.mod", "module example.com/m\n\ngo 1.22\n");
    write(
        root,
        "conf/conf.go",
        "package conf\n\nimport \"os\"\n\nfunc Explained() string {\n\tb, err := os.ReadFile(\"a\")\n\tif err != nil {\n\t\t// A missing file means the defaults apply.\n\t}\n\treturn string(b)\n}\n\nfunc Silent() string {\n\tb, err := os.ReadFile(\"a\")\n\tif err != nil {\n\t}\n\treturn string(b)\n}\n",
    );

    let found = flagged(root, FindingKind::SwallowedError);
    let java = "src/main/java/p/Parse.java";
    assert!(
        !mentions(&found, java, "`explained`"),
        "explained by a comment: {found:?}"
    );
    assert!(
        !mentions(&found, java, "`named`"),
        "variable named `ignored`: {found:?}"
    );
    assert!(
        mentions(&found, java, "`silent`"),
        "positive control: empty and unexplained: {found:?}"
    );
    assert!(
        mentions(&found, java, "`todo`"),
        "positive control: a TODO explains nothing: {found:?}"
    );
    assert!(
        !in_file(&found, "lib/explained.js"),
        "explained by a comment: {found:?}"
    );
    assert!(
        in_file(&found, "lib/silent.js"),
        "positive control: empty JS catch: {found:?}"
    );
    assert!(
        !mentions(&found, "conf/conf.go", "`Explained`"),
        "explained by a comment: {found:?}"
    );
    assert!(
        mentions(&found, "conf/conf.go", "`Silent`"),
        "positive control: empty Go check: {found:?}"
    );
}

// @req(CP-48)
#[test]
fn python_optional_imports_iterator_ends_and_explained_excepts_are_not_swallowed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cases = [
        (
            "pkg/optional.py",
            "try:\n    import simplejson as json\nexcept ImportError:\n    pass\n",
        ),
        (
            "pkg/missing.py",
            "try:\n    import ujson\nexcept (ImportError, ModuleNotFoundError):\n    pass\n",
        ),
        (
            "pkg/iterator.py",
            "def first(it):\n    try:\n        return next(it)\n    except StopIteration:\n        pass\n    return None\n",
        ),
        (
            "pkg/commented.py",
            "def load(v, loads):\n    try:\n        v = loads(v)\n    except Exception:\n        # Keep the value as a string if loading failed.\n        pass\n    return v\n",
        ),
        (
            "pkg/silent.py",
            "def pick(rows, key):\n    try:\n        rows.sort(key=key)\n    except ValueError:\n        pass\n    return rows\n",
        ),
        (
            "pkg/mixed.py",
            "try:\n    import gae\nexcept (ImportError, AttributeError):\n    pass\n",
        ),
    ];
    for (path, text) in cases {
        write(root, path, text);
    }

    let found = flagged(root, FindingKind::SwallowedError);
    assert!(
        !in_file(&found, "pkg/optional.py"),
        "optional import: {found:?}"
    );
    assert!(
        !in_file(&found, "pkg/missing.py"),
        "optional import: {found:?}"
    );
    assert!(
        !in_file(&found, "pkg/iterator.py"),
        "end of an iterator: {found:?}"
    );
    assert!(
        !in_file(&found, "pkg/commented.py"),
        "explained by a comment: {found:?}"
    );
    assert!(
        in_file(&found, "pkg/silent.py"),
        "positive control: unexplained ValueError: {found:?}"
    );
    assert!(
        in_file(&found, "pkg/mixed.py"),
        "positive control: AttributeError is not an expected condition: {found:?}"
    );
}

// @req(CP-48)
#[test]
fn deliberate_defaults_are_not_placeholders_but_stubs_still_are() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "src/log.rs",
        "pub struct Logger;\n\npub trait Sink {\n    fn flush(&self);\n}\n\nimpl Sink for Logger {\n    fn flush(&self) {}\n}\n\nimpl Logger {\n    pub fn rotate(&self) {}\n}\n",
    );
    write(
        root,
        "app/handlers.py",
        "class Collector:\n    def __enter__(self):\n        pass\n\n    def add_headers(self, request):\n        \"\"\"Does nothing by default, but is left for overriding by subclasses.\"\"\"\n        pass\n\n    def add_header(self, key, val):\n        raise NotImplementedError(\"Cookie headers should be added with add_unredirected_header()\")\n\n    def charge(self, amount):\n        \"\"\"Charge the card.\"\"\"\n        pass\n\n    def refund(self, amount):\n        raise NotImplementedError(\"Not implemented yet\")\n\n    def close(self):\n        raise NotImplementedError\n",
    );

    let found = flagged(root, FindingKind::PlaceholderImpl);
    assert!(
        !mentions(&found, "src/log.rs", "`flush`"),
        "trait impl: {found:?}"
    );
    assert!(
        mentions(&found, "src/log.rs", "`rotate`"),
        "positive control: inherent empty method: {found:?}"
    );
    let py = "app/handlers.py";
    assert!(
        !mentions(&found, py, "`__enter__`"),
        "protocol method: {found:?}"
    );
    assert!(
        !mentions(&found, py, "`add_headers`"),
        "documented no-op: {found:?}"
    );
    assert!(
        !mentions(&found, py, "`add_header`"),
        "explained refusal: {found:?}"
    );
    assert!(
        mentions(&found, py, "`charge`"),
        "positive control: a docstring is not a reason: {found:?}"
    );
    assert!(
        mentions(&found, py, "`refund`"),
        "positive control: placeholder message: {found:?}"
    );
    assert!(
        mentions(&found, py, "`close`"),
        "positive control: bare refusal: {found:?}"
    );
}

// @req(CP-48)
#[test]
fn rust_locals_set_by_closures_or_through_mut_borrows_are_not_constants() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        "Cargo.toml",
        "[package]\nname = \"e\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    write(
        root,
        "src/lib.rs",
        "pub fn run<F: FnMut()>(mut f: F) {\n    f();\n}\n\npub fn fill(x: &mut i32) {\n    *x = 7;\n}\n",
    );
    write(
        root,
        "tests/escape.rs",
        "use e::{fill, run};\n\n#[test]\nfn closure() {\n    let mut called = false;\n    run(|| {\n        called = true;\n    });\n    assert!(called);\n}\n\n#[test]\nfn borrowed() {\n    let mut n = 0;\n    fill(&mut n);\n    assert_eq!(n, 7);\n}\n\n#[test]\nfn constant() {\n    let n = 7;\n    run(|| {});\n    assert_eq!(n, 7);\n}\n",
    );

    let found = flagged(root, FindingKind::DisconnectedAssertion);
    let file = "tests/escape.rs";
    assert!(
        !mentions(&found, file, "`closure`"),
        "set by a closure: {found:?}"
    );
    assert!(
        !mentions(&found, file, "`borrowed`"),
        "written through `&mut`: {found:?}"
    );
    assert!(
        mentions(&found, file, "`constant`"),
        "positive control: plain constant: {found:?}"
    );
}
