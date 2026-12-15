//! v0.29.0: repository symbol index and interprocedural evidence (CP-57).
//!
//! Every case is a small multi-file repository. A test that asserts only
//! through a helper imported from another package must be credited; a test
//! whose helper is production code, provably never asserts, is reached
//! only through a dynamic import, or is shadowed by an import of a
//! non-asserting function must not be.

use std::fs;
use std::path::Path;
use std::process::Command;

struct Case {
    name: &'static str,
    files: &'static [(&'static str, &'static str)],
    /// The test file whose findings are checked.
    test: &'static str,
    /// Whether that file must report `assertionless_test`.
    assertionless: bool,
}

fn write(root: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let p = root.join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
}

fn scan(root: &Path) -> serde_json::Value {
    // `CODEPROOF_FIXTURE_BIN` scores another build on the same fixtures.
    let bin = std::env::var("CODEPROOF_FIXTURE_BIN")
        .unwrap_or_else(|_| env!("CARGO_BIN_EXE_codeproof").to_string());
    let out = Command::new(bin)
        .args(["--color", "never", "scan"])
        .arg(root)
        .args(["--format", "json", "--no-cache"])
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)))
}

fn assertionless_in(report: &serde_json::Value, file: &str) -> bool {
    report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["file"] == file && f["kind"] == "assertionless_test")
}

const PY_CHECKS: &str = "def assert_ok(x):\n    assert x > 0\n";
const GO_MOD: &str = "module example.com/m\n\ngo 1.22\n";
const GO_TESTUTIL: &str = "package testutil\n\nimport \"testing\"\n\nfunc Equal(t *testing.T, a, b int) {\n\tif a != b {\n\t\tt.Errorf(\"%d != %d\", a, b)\n\t}\n}\n";
const JS_EXPECT: &str = "const assert = require('assert');\nfunction expectOk(v) {\n  assert.ok(v);\n}\nmodule.exports = { expectOk };\n";
const JAVA_CHECKS: &str = "package com.acme.testing;\n\nimport static org.junit.Assert.assertTrue;\n\npublic final class Checks {\n  public static void checkValid(int x) {\n    assertTrue(x > 0);\n  }\n}\n";

fn cases() -> Vec<Case> {
    vec![
        // ---------------------------------------------------------------
        // Python
        Case {
            name: "py: from-import of a helper in another package",
            files: &[
                ("tests/support/checks.py", PY_CHECKS),
                (
                    "tests/unit/test_a.py",
                    "from tests.support.checks import assert_ok\n\ndef test_a():\n    assert_ok(1)\n",
                ),
            ],
            test: "tests/unit/test_a.py",
            assertionless: false,
        },
        Case {
            name: "py: module alias",
            files: &[
                ("tests/support/checks.py", PY_CHECKS),
                (
                    "tests/unit/test_a.py",
                    "import tests.support.checks as c\n\ndef test_a():\n    c.assert_ok(1)\n",
                ),
            ],
            test: "tests/unit/test_a.py",
            assertionless: false,
        },
        Case {
            name: "py: submodule through from-import",
            files: &[
                ("tests/support/__init__.py", ""),
                ("tests/support/checks.py", PY_CHECKS),
                (
                    "tests/unit/test_a.py",
                    "from tests.support import checks\n\ndef test_a():\n    checks.assert_ok(1)\n",
                ),
            ],
            test: "tests/unit/test_a.py",
            assertionless: false,
        },
        Case {
            name: "py: relative import of a non-test helper module",
            files: &[
                ("tests/unit/__init__.py", ""),
                ("tests/unit/helpers.py", PY_CHECKS),
                (
                    "tests/unit/test_a.py",
                    "from .helpers import assert_ok\n\ndef test_a():\n    assert_ok(1)\n",
                ),
            ],
            test: "tests/unit/test_a.py",
            assertionless: false,
        },
        Case {
            name: "py: star import",
            files: &[
                ("tests/support/checks.py", PY_CHECKS),
                (
                    "tests/unit/test_a.py",
                    "from tests.support.checks import *\n\ndef test_a():\n    assert_ok(1)\n",
                ),
            ],
            test: "tests/unit/test_a.py",
            assertionless: false,
        },
        Case {
            name: "py: alias of an imported helper",
            files: &[
                ("tests/support/checks.py", PY_CHECKS),
                (
                    "tests/unit/test_a.py",
                    "from tests.support.checks import assert_ok as ok\n\ndef test_a():\n    ok(1)\n",
                ),
            ],
            test: "tests/unit/test_a.py",
            assertionless: false,
        },
        Case {
            name: "py: helper two hops away, across modules",
            files: &[
                ("tests/support/base.py", "def verify(x):\n    assert x\n"),
                (
                    "tests/support/checks.py",
                    "from tests.support.base import verify\n\ndef check(x):\n    verify(x)\n",
                ),
                (
                    "tests/unit/test_a.py",
                    "from tests.support.checks import check\n\ndef test_a():\n    check(1)\n",
                ),
            ],
            test: "tests/unit/test_a.py",
            assertionless: false,
        },
        Case {
            name: "py: re-export from a package __init__",
            files: &[
                (
                    "tests/support/__init__.py",
                    "from .checks import assert_ok\n",
                ),
                ("tests/support/checks.py", PY_CHECKS),
                (
                    "tests/unit/test_a.py",
                    "from tests.support import assert_ok\n\ndef test_a():\n    assert_ok(1)\n",
                ),
            ],
            test: "tests/unit/test_a.py",
            assertionless: false,
        },
        Case {
            name: "py: an asserting cycle asserts",
            files: &[
                (
                    "tests/support/loop.py",
                    "def a(x):\n    if x:\n        b(x - 1)\n\ndef b(x):\n    assert x >= 0\n    a(x)\n",
                ),
                (
                    "tests/unit/test_a.py",
                    "from tests.support.loop import a\n\ndef test_a():\n    a(3)\n",
                ),
            ],
            test: "tests/unit/test_a.py",
            assertionless: false,
        },
        Case {
            name: "py: an imported helper that does not assert",
            files: &[
                ("tests/support/make.py", "def build():\n    return 1\n"),
                (
                    "tests/unit/test_a.py",
                    "from tests.support.make import build\n\ndef test_a():\n    build()\n",
                ),
            ],
            test: "tests/unit/test_a.py",
            assertionless: true,
        },
        Case {
            name: "py: a production function that asserts is not a test helper",
            files: &[
                (
                    "app/core.py",
                    "def validate(x):\n    assert x > 0\n    return x\n",
                ),
                (
                    "tests/test_a.py",
                    "from app.core import validate\n\ndef test_a():\n    validate(1)\n",
                ),
            ],
            test: "tests/test_a.py",
            assertionless: true,
        },
        Case {
            name: "py: a cycle that never asserts is not credited",
            files: &[
                (
                    "tests/support/loop.py",
                    "def a(x):\n    if x:\n        b(x - 1)\n\ndef b(x):\n    a(x)\n",
                ),
                (
                    "tests/unit/test_a.py",
                    "from tests.support.loop import a\n\ndef test_a():\n    a(3)\n",
                ),
            ],
            test: "tests/unit/test_a.py",
            assertionless: true,
        },
        Case {
            name: "py: a dynamic import is never resolved",
            files: &[
                ("tests/support/checks.py", PY_CHECKS),
                (
                    "tests/unit/test_a.py",
                    "import importlib\n\ndef test_a():\n    h = importlib.import_module('tests.support.checks')\n    h.assert_ok(1)\n",
                ),
            ],
            test: "tests/unit/test_a.py",
            assertionless: true,
        },
        Case {
            name: "py: an import shadows a same-named scope helper",
            files: &[
                ("tests/conftest.py", "def check(x):\n    assert x\n"),
                ("app/util.py", "def check(x):\n    return x\n"),
                (
                    "tests/test_a.py",
                    "from app.util import check\n\ndef test_a():\n    check(1)\n",
                ),
            ],
            test: "tests/test_a.py",
            assertionless: true,
        },
        Case {
            name: "py: without the import the scope helper still counts",
            files: &[
                ("tests/conftest.py", "def check(x):\n    assert x\n"),
                ("app/util.py", "def check(x):\n    return x\n"),
                ("tests/test_a.py", "def test_a():\n    check(1)\n"),
            ],
            test: "tests/test_a.py",
            assertionless: false,
        },
        // ---------------------------------------------------------------
        // JavaScript
        Case {
            name: "js: destructured require of a helper outside the test tree",
            files: &[
                ("helpers/expect.js", JS_EXPECT),
                (
                    "src/a.test.js",
                    "const { expectOk } = require('../helpers/expect');\n\ntest('a', () => {\n  expectOk(1);\n});\n",
                ),
            ],
            test: "src/a.test.js",
            assertionless: false,
        },
        Case {
            name: "js: ESM named import with an alias",
            files: &[
                (
                    "helpers/expect.js",
                    "import assert from 'assert';\nexport function expectOk(v) {\n  assert.ok(v);\n}\n",
                ),
                (
                    "src/a.test.js",
                    "import { expectOk as ok } from '../helpers/expect.js';\n\ntest('a', () => {\n  ok(1);\n});\n",
                ),
            ],
            test: "src/a.test.js",
            assertionless: false,
        },
        Case {
            name: "js: namespace import",
            files: &[
                (
                    "helpers/expect.js",
                    "import assert from 'assert';\nexport function expectOk(v) {\n  assert.ok(v);\n}\n",
                ),
                (
                    "src/a.test.js",
                    "import * as h from '../helpers/expect';\n\ntest('a', () => {\n  h.expectOk(1);\n});\n",
                ),
            ],
            test: "src/a.test.js",
            assertionless: false,
        },
        Case {
            name: "js: directory index",
            files: &[
                ("helpers/index.js", JS_EXPECT),
                (
                    "src/a.test.js",
                    "const { expectOk } = require('../helpers');\n\ntest('a', () => {\n  expectOk(1);\n});\n",
                ),
            ],
            test: "src/a.test.js",
            assertionless: false,
        },
        Case {
            name: "js: an imported helper that does not assert",
            files: &[
                (
                    "helpers/make.js",
                    "function build() {\n  return 1;\n}\nmodule.exports = { build };\n",
                ),
                (
                    "src/a.test.js",
                    "const { build } = require('../helpers/make');\n\ntest('a', () => {\n  build();\n});\n",
                ),
            ],
            test: "src/a.test.js",
            assertionless: true,
        },
        Case {
            name: "js: a dynamic require is never resolved",
            files: &[
                ("helpers/expect.js", JS_EXPECT),
                (
                    "src/a.test.js",
                    "const name = '../helpers/expect';\nconst h = require(name);\n\ntest('a', () => {\n  h.expectOk(1);\n});\n",
                ),
            ],
            test: "src/a.test.js",
            assertionless: true,
        },
        // ---------------------------------------------------------------
        // Java
        Case {
            name: "java: static import from another package",
            files: &[
                ("src/test/java/com/acme/testing/Checks.java", JAVA_CHECKS),
                (
                    "src/test/java/com/acme/app/AppTest.java",
                    "package com.acme.app;\n\nimport static com.acme.testing.Checks.checkValid;\n\nimport org.junit.Test;\n\npublic class AppTest {\n  @Test\n  public void valid() {\n    checkValid(1);\n  }\n}\n",
                ),
            ],
            test: "src/test/java/com/acme/app/AppTest.java",
            assertionless: false,
        },
        Case {
            name: "java: class import, qualified call",
            files: &[
                ("src/test/java/com/acme/testing/Checks.java", JAVA_CHECKS),
                (
                    "src/test/java/com/acme/app/AppTest.java",
                    "package com.acme.app;\n\nimport com.acme.testing.Checks;\nimport org.junit.Test;\n\npublic class AppTest {\n  @Test\n  public void valid() {\n    Checks.checkValid(1);\n  }\n}\n",
                ),
            ],
            test: "src/test/java/com/acme/app/AppTest.java",
            assertionless: false,
        },
        Case {
            name: "java: static star import",
            files: &[
                ("src/test/java/com/acme/testing/Checks.java", JAVA_CHECKS),
                (
                    "src/test/java/com/acme/app/AppTest.java",
                    "package com.acme.app;\n\nimport static com.acme.testing.Checks.*;\n\nimport org.junit.Test;\n\npublic class AppTest {\n  @Test\n  public void valid() {\n    checkValid(1);\n  }\n}\n",
                ),
            ],
            test: "src/test/java/com/acme/app/AppTest.java",
            assertionless: false,
        },
        Case {
            name: "java: helper two hops away",
            files: &[
                (
                    "src/test/java/com/acme/testing/Base.java",
                    "package com.acme.testing;\n\nimport static org.junit.Assert.assertTrue;\n\npublic final class Base {\n  public static void positive(int x) {\n    assertTrue(x > 0);\n  }\n}\n",
                ),
                (
                    "src/test/java/com/acme/testing/Checks.java",
                    "package com.acme.testing;\n\npublic final class Checks {\n  public static void checkValid(int x) {\n    Base.positive(x);\n  }\n}\n",
                ),
                (
                    "src/test/java/com/acme/app/AppTest.java",
                    "package com.acme.app;\n\nimport static com.acme.testing.Checks.checkValid;\n\nimport org.junit.Test;\n\npublic class AppTest {\n  @Test\n  public void valid() {\n    checkValid(1);\n  }\n}\n",
                ),
            ],
            test: "src/test/java/com/acme/app/AppTest.java",
            assertionless: false,
        },
        Case {
            name: "java: a validating production method is not a test helper",
            files: &[
                (
                    "src/main/java/com/acme/app/Reader.java",
                    "package com.acme.app;\n\npublic class Reader {\n  public void checkOpen() {\n    expect(true);\n  }\n  private void expect(boolean b) {\n    if (!b) throw new IllegalStateException();\n  }\n}\n",
                ),
                (
                    "src/test/java/com/acme/app/ReaderTest.java",
                    "package com.acme.app;\n\nimport org.junit.Test;\n\npublic class ReaderTest {\n  @Test\n  public void open() {\n    new Reader().checkOpen();\n  }\n}\n",
                ),
            ],
            test: "src/test/java/com/acme/app/ReaderTest.java",
            assertionless: true,
        },
        // ---------------------------------------------------------------
        // Go
        Case {
            name: "go: helper package of the same module",
            files: &[
                ("go.mod", GO_MOD),
                ("internal/testutil/testutil.go", GO_TESTUTIL),
                (
                    "calc/calc_test.go",
                    "package calc\n\nimport (\n\t\"testing\"\n\n\t\"example.com/m/internal/testutil\"\n)\n\nfunc TestAdd(t *testing.T) {\n\ttestutil.Equal(t, 1+1, 2)\n}\n",
                ),
            ],
            test: "calc/calc_test.go",
            assertionless: false,
        },
        Case {
            name: "go: aliased import",
            files: &[
                ("go.mod", GO_MOD),
                ("internal/testutil/testutil.go", GO_TESTUTIL),
                (
                    "calc/calc_test.go",
                    "package calc\n\nimport (\n\t\"testing\"\n\n\ttu \"example.com/m/internal/testutil\"\n)\n\nfunc TestAdd(t *testing.T) {\n\ttu.Equal(t, 1+1, 2)\n}\n",
                ),
            ],
            test: "calc/calc_test.go",
            assertionless: false,
        },
        Case {
            name: "go: package named unlike its directory",
            files: &[
                ("go.mod", GO_MOD),
                (
                    "internal/th/th.go",
                    "package testhelp\n\nimport \"testing\"\n\nfunc Equal(t *testing.T, a, b int) {\n\tif a != b {\n\t\tt.Fatalf(\"%d != %d\", a, b)\n\t}\n}\n",
                ),
                (
                    "calc/calc_test.go",
                    "package calc\n\nimport (\n\t\"testing\"\n\n\t\"example.com/m/internal/th\"\n)\n\nfunc TestAdd(t *testing.T) {\n\ttesthelp.Equal(t, 1+1, 2)\n}\n",
                ),
            ],
            test: "calc/calc_test.go",
            assertionless: false,
        },
        Case {
            name: "go: dot import",
            files: &[
                ("go.mod", GO_MOD),
                ("internal/testutil/testutil.go", GO_TESTUTIL),
                (
                    "calc/calc_test.go",
                    "package calc\n\nimport (\n\t\"testing\"\n\n\t. \"example.com/m/internal/testutil\"\n)\n\nfunc TestAdd(t *testing.T) {\n\tEqual(t, 1+1, 2)\n}\n",
                ),
            ],
            test: "calc/calc_test.go",
            assertionless: false,
        },
        Case {
            name: "go: helper two hops away in the helper package",
            files: &[
                ("go.mod", GO_MOD),
                (
                    "internal/testutil/testutil.go",
                    "package testutil\n\nimport \"testing\"\n\nfunc Equal(t *testing.T, a, b int) {\n\tcheck(t, a == b)\n}\n\nfunc check(t *testing.T, ok bool) {\n\tif !ok {\n\t\tt.Error(\"mismatch\")\n\t}\n}\n",
                ),
                (
                    "calc/calc_test.go",
                    "package calc\n\nimport (\n\t\"testing\"\n\n\t\"example.com/m/internal/testutil\"\n)\n\nfunc TestAdd(t *testing.T) {\n\ttestutil.Equal(t, 1+1, 2)\n}\n",
                ),
            ],
            test: "calc/calc_test.go",
            assertionless: false,
        },
        Case {
            name: "go: a production package that panics is not a test helper",
            files: &[
                ("go.mod", GO_MOD),
                (
                    "util/must.go",
                    "package util\n\nfunc Must(ok bool) {\n\tif !ok {\n\t\tpanic(\"no\")\n\t}\n}\n",
                ),
                (
                    "calc/calc_test.go",
                    "package calc\n\nimport (\n\t\"testing\"\n\n\t\"example.com/m/util\"\n)\n\nfunc TestAdd(t *testing.T) {\n\tutil.Must(1+1 == 2)\n}\n",
                ),
            ],
            test: "calc/calc_test.go",
            assertionless: true,
        },
    ]
}

// @req(CP-57)
#[test]
fn interprocedural_fixtures_credit_only_resolved_asserting_helpers() {
    let cases = cases();
    assert!(cases.len() >= 30, "only {} fixtures", cases.len());
    let mut wrong = Vec::new();
    for case in &cases {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), case.files);
        let report = scan(dir.path());
        let got = assertionless_in(&report, case.test);
        if got != case.assertionless {
            wrong.push(format!(
                "{}: expected assertionless={}, got {got}\n{report}",
                case.name, case.assertionless
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

fn index_json(root: &Path) -> serde_json::Value {
    let out = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .args(["index"])
        .arg(root)
        .args(["--format", "json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

// @req(CP-57)
#[test]
fn the_index_reports_resolution_and_abstentions() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        &[
            ("tests/support/checks.py", PY_CHECKS),
            ("tests/support/make.py", "def build():\n    return 1\n"),
            (
                "tests/test_a.py",
                "import os\nimport importlib\nfrom tests.support.checks import assert_ok\nfrom .missing import nothing\nfrom tests.support.make import build\n\ndef test_a():\n    importlib.import_module('x')\n    assert_ok(build())\n",
            ),
        ],
    );
    let r = index_json(dir.path());
    assert_eq!(r["schema_version"], "1.0");
    let py = &r["languages"]["python"];
    assert_eq!(py["files"], 3);
    assert_eq!(py["imports"], 6);
    assert_eq!(py["resolved"], 2);
    assert_eq!(py["external"], 2);
    assert_eq!(py["abstained"], 2);
    assert_eq!(py["asserting"], 1);
    // `build` and the test function itself.
    assert_eq!(py["not_asserting"], 2);
    let reasons: Vec<&str> = r["abstentions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["reason"].as_str().unwrap())
        .collect();
    assert_eq!(reasons, ["unresolved relative import", "dynamic import"]);
    assert_eq!(r["abstentions"][0]["line"], 4);
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .args(["-c", "user.email=t@t", "-c", "user.name=t"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
        .status
        .success();
    assert!(ok, "git {args:?}");
}

fn impact(root: &Path) -> serde_json::Value {
    let out = Command::new(env!("CARGO_BIN_EXE_codeproof"))
        .args(["impact"])
        .arg(root)
        .args(["--base", "HEAD", "--format", "json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn selected(report: &serde_json::Value) -> Vec<String> {
    report["selected"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["file"].as_str().unwrap().to_string())
        .collect()
}

// @req(CP-57)
#[test]
fn impact_selects_the_tests_that_import_a_change_transitively() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        &[
            ("app/core.py", "def add(a, b):\n    return a + b\n"),
            (
                "app/api.py",
                "from app.core import add\n\ndef total(x):\n    return add(x, 1)\n",
            ),
            ("app/other.py", "def name():\n    return 'x'\n"),
            (
                "tests/test_core.py",
                "from app.core import add\n\ndef test_add():\n    assert add(1, 2) == 3\n",
            ),
            (
                "tests/test_api.py",
                "from app.api import total\n\ndef test_total():\n    assert total(1) == 2\n",
            ),
            (
                "tests/test_other.py",
                "from app.other import name\n\ndef test_name():\n    assert name() == 'x'\n",
            ),
        ],
    );
    git(root, &["init", "-q"]);
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", "init"]);

    let r = impact(root);
    assert!(selected(&r).is_empty(), "{r}");
    assert_eq!(r["test_files"], 3);

    fs::write(
        root.join("app/core.py"),
        "def add(a, b):\n    return b + a\n",
    )
    .unwrap();
    let r = impact(root);
    assert_eq!(
        selected(&r),
        ["tests/test_api.py", "tests/test_core.py"],
        "{r}"
    );
    assert_eq!(r["everything"], false);
    let api = r["selected"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["file"] == "tests/test_api.py")
        .unwrap();
    assert_eq!(api["reason"], "imports app/core.py");

    // Documentation changes select nothing more...
    fs::write(root.join("README.md"), "# x\n").unwrap();
    assert_eq!(selected(&impact(root)).len(), 2);
    // ...but a change the index cannot scope selects everything.
    fs::write(root.join("setup.cfg"), "[x]\n").unwrap();
    let r = impact(root);
    assert_eq!(r["everything"], true);
    assert_eq!(selected(&r).len(), 3);
}

// @req(CP-57)
#[test]
fn impact_selects_a_test_whose_imports_were_abstained_on() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        &[
            ("app/core.py", "def add(a, b):\n    return a + b\n"),
            ("app/other.py", "def name():\n    return 'x'\n"),
            (
                "tests/test_dyn.py",
                "import importlib\n\ndef test_dyn():\n    m = importlib.import_module('app.core')\n    assert m.add(1, 2) == 3\n",
            ),
            (
                "tests/test_other.py",
                "from app.other import name\n\ndef test_name():\n    assert name() == 'x'\n",
            ),
        ],
    );
    git(root, &["init", "-q"]);
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", "init"]);
    fs::write(
        root.join("app/core.py"),
        "def add(a, b):\n    return b + a\n",
    )
    .unwrap();
    let r = impact(root);
    assert_eq!(selected(&r), ["tests/test_dyn.py"], "{r}");
}
