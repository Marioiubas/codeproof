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
const JS_EXPECT: &str = "const { assert } = require('chai');\nfunction expectOk(v) {\n  assert.ok(v);\n}\nmodule.exports = { expectOk };\n";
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
            // Since 1.0.0-rc.10: which module it is, is written there.
            name: "py: an import by a name that is written there is resolved",
            files: &[
                ("tests/support/checks.py", PY_CHECKS),
                (
                    "tests/unit/test_a.py",
                    "import importlib\n\ndef test_a():\n    h = importlib.import_module('tests.support.checks')\n    h.assert_ok(1)\n",
                ),
            ],
            test: "tests/unit/test_a.py",
            assertionless: false,
        },
        Case {
            name: "py: a dynamic import is never resolved",
            files: &[
                ("tests/support/checks.py", PY_CHECKS),
                (
                    "tests/unit/test_a.py",
                    "import importlib\n\nNAME = 'tests.support.checks'\n\ndef test_a():\n    h = importlib.import_module(NAME)\n    h.assert_ok(1)\n",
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
                    "import { assert } from 'chai';\nexport function expectOk(v) {\n  assert.ok(v);\n}\n",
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
                    "import { assert } from 'chai';\nexport function expectOk(v) {\n  assert.ok(v);\n}\n",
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
        // ---------------------------------------------------------------
        // Adversarial debug pass: none of these may be credited.
        Case {
            name: "js: a production module importing node's assert is not a test helper",
            files: &[
                (
                    "lib/parse.js",
                    "const assert = require('assert');\nfunction parse(i) {\n  assert(typeof i === 'string');\n  return i.split(',');\n}\nmodule.exports = { parse };\n",
                ),
                (
                    "test/parse.test.js",
                    "const { parse } = require('../lib/parse');\n\ntest('parses', () => {\n  parse('a,b');\n});\n",
                ),
            ],
            test: "test/parse.test.js",
            assertionless: true,
        },
        Case {
            name: "python: a method call on a value is not the same-named helper",
            files: &[
                (
                    "app/core.py",
                    "class Thing:\n    def check(self, x):\n        return x\n",
                ),
                (
                    "testing/support.py",
                    "def check(x):\n    assert x\n\ndef run_it(thing, x):\n    thing.check(x)\n",
                ),
                (
                    "tests/test_a.py",
                    "from app.core import Thing\nfrom testing.support import run_it\n\ndef test_collision():\n    run_it(Thing(), 0)\n",
                ),
            ],
            test: "tests/test_a.py",
            assertionless: true,
        },
        Case {
            name: "js: a method call on a parameter is not the same-named helper",
            files: &[
                (
                    "support/helpers.js",
                    "const { assert } = require('chai');\nfunction check(x) { assert.ok(x); }\nfunction build(api) { api.check(); }\nmodule.exports = { check, build };\n",
                ),
                (
                    "test/a.test.js",
                    "const { build } = require('../support/helpers');\nconst api = { check() { return 1; } };\n\ntest('collision', () => {\n  build(api);\n});\n",
                ),
            ],
            test: "test/a.test.js",
            assertionless: true,
        },
        Case {
            name: "go: an interface method call is not the same-named helper",
            files: &[
                ("go.mod", GO_MOD),
                (
                    "testutil/util.go",
                    "package testutil\n\nimport \"testing\"\n\nfunc Equal(t *testing.T, a, b int) {\n\tif a != b {\n\t\tt.Fatalf(\"no\")\n\t}\n}\n\ntype Cmp interface{ Equal(a, b int) bool }\n\nfunc Use(c Cmp) {\n\tc.Equal(1, 2)\n}\n",
                ),
                (
                    "app/app.go",
                    "package app\n\ntype C struct{}\n\nfunc (C) Equal(a, b int) bool { return a == b }\n",
                ),
                (
                    "app/app_test.go",
                    "package app\n\nimport (\n\t\"testing\"\n\n\t\"example.com/m/testutil\"\n)\n\nfunc TestCollision(t *testing.T) {\n\ttestutil.Use(C{})\n}\n",
                ),
            ],
            test: "app/app_test.go",
            assertionless: true,
        },
        Case {
            name: "python: an imported helper redefined in the test file",
            files: &[
                ("testing/support.py", "def check(x):\n    assert x\n"),
                (
                    "tests/test_a.py",
                    "from testing.support import check\n\ndef check(x):\n    return x\n\ndef test_redefined():\n    check(0)\n",
                ),
            ],
            test: "tests/test_a.py",
            assertionless: true,
        },
        Case {
            name: "python: an imported helper rebound to a local",
            files: &[
                ("testing/support.py", "def check(x):\n    assert x\n"),
                (
                    "tests/test_a.py",
                    "from testing.support import check\n\ndef test_local():\n    check = print\n    check(0)\n",
                ),
            ],
            test: "tests/test_a.py",
            assertionless: true,
        },
        Case {
            name: "python: a name imported twice, the second does not assert",
            files: &[
                ("testing/a.py", "def check(x):\n    assert x\n"),
                ("testing/b.py", "def check(x):\n    return x\n"),
                (
                    "tests/test_b.py",
                    "from testing.a import check\nfrom testing.b import check\n\ndef test_rebound():\n    check(0)\n",
                ),
            ],
            test: "tests/test_b.py",
            assertionless: true,
        },
        Case {
            name: "python: a re-export overridden in the package",
            files: &[
                (
                    "testing/__init__.py",
                    "from .a import check\nfrom .b import check\n",
                ),
                ("testing/a.py", "def check(x):\n    assert x\n"),
                ("testing/b.py", "def check(x):\n    return x\n"),
                (
                    "tests/test_a.py",
                    "from testing import check\n\ndef test_reexport():\n    check(0)\n",
                ),
            ],
            test: "tests/test_a.py",
            assertionless: true,
        },
        Case {
            name: "python: a function named like an asserting method",
            files: &[
                (
                    "testing/support.py",
                    "class Matcher:\n    def matches(self, x):\n        assert x\n\ndef matches(x):\n    return bool(x)\n",
                ),
                (
                    "tests/test_a.py",
                    "from testing.support import matches\n\ndef test_m():\n    matches(0)\n",
                ),
            ],
            test: "tests/test_a.py",
            assertionless: true,
        },
        Case {
            name: "java: an unrelated call named like an imported class's asserting method",
            files: &[
                (
                    "src/main/java/com/acme/Reader.java",
                    "package com.acme;\n\npublic class Reader {\n    public String read() { return \"x\"; }\n}\n",
                ),
                (
                    "src/testFixtures/java/com/acme/testing/Fixtures.java",
                    "package com.acme.testing;\n\nimport static org.junit.Assert.assertNotNull;\n\npublic class Fixtures {\n    public static final String NAME = \"n\";\n    public static String read(String p) {\n        assertNotNull(p);\n        return p;\n    }\n}\n",
                ),
                (
                    "src/test/java/com/acme/ReaderTest.java",
                    "package com.acme;\n\nimport com.acme.testing.Fixtures;\nimport org.junit.Test;\n\npublic class ReaderTest {\n    @Test\n    public void readsSomething() {\n        Reader reader = new Reader();\n        String name = Fixtures.NAME;\n        reader.read();\n    }\n}\n",
                ),
            ],
            test: "src/test/java/com/acme/ReaderTest.java",
            assertionless: true,
        },
        Case {
            name: "go: err.Error() in a support package is not a failure",
            files: &[
                ("go.mod", GO_MOD),
                (
                    "testutil/util.go",
                    "package testutil\n\nfunc Describe(err error) string {\n\tif err == nil {\n\t\treturn \"\"\n\t}\n\treturn err.Error()\n}\n",
                ),
                (
                    "app/app_test.go",
                    "package app\n\nimport (\n\t\"errors\"\n\t\"testing\"\n\n\t\"example.com/m/testutil\"\n)\n\nfunc TestDescribe(t *testing.T) {\n\ttestutil.Describe(errors.New(\"x\"))\n}\n",
                ),
            ],
            test: "app/app_test.go",
            assertionless: true,
        },
        Case {
            name: "js: an imported helper shadowed by a callback parameter",
            files: &[
                (
                    "support/c.js",
                    "const { assert } = require('chai');\nfunction check(x) { assert.ok(x); }\nmodule.exports = { check };\n",
                ),
                (
                    "test/a.test.js",
                    "const { check } = require('../support/c');\n\ntest('a', () => {\n  [0].forEach((check) => check(0));\n});\n",
                ),
            ],
            test: "test/a.test.js",
            assertionless: true,
        },
        Case {
            name: "python: an imported helper shadowed by a fixture parameter",
            files: &[
                ("testing/support.py", "def check(x):\n    assert x\n"),
                (
                    "tests/test_a.py",
                    "from testing.support import check\n\ndef test_p(check):\n    check(0)\n",
                ),
            ],
            test: "tests/test_a.py",
            assertionless: true,
        },
        Case {
            name: "python: a star-imported name the test file defines itself",
            files: &[
                ("testing/support.py", "def check(x):\n    assert x\n"),
                (
                    "tests/test_a.py",
                    "from testing.support import *\n\ndef check(x):\n    return x\n\ndef test_s():\n    check(0)\n",
                ),
            ],
            test: "tests/test_a.py",
            assertionless: true,
        },
        Case {
            name: "python: a method is not a module function",
            files: &[
                (
                    "testing/support.py",
                    "class Matcher:\n    def verify(self, x):\n        assert x\n",
                ),
                (
                    "tests/test_a.py",
                    "import testing.support as s\n\ndef test_v():\n    s.verify(1)\n",
                ),
            ],
            test: "tests/test_a.py",
            assertionless: true,
        },
        // Positive controls for the summary rules.
        Case {
            name: "python: a helper asserts if any resolved callee asserts",
            files: &[
                (
                    "testing/support.py",
                    "def quiet(x):\n    return x\n\ndef loud(x):\n    assert x\n\ndef both(x):\n    quiet(x)\n    loud(x)\n",
                ),
                (
                    "tests/test_a.py",
                    "from testing.support import both\n\ndef test_both():\n    both(1)\n",
                ),
            ],
            test: "tests/test_a.py",
            assertionless: false,
        },
        Case {
            name: "python: an import of a helper with an unresolved callee does not shadow a scope helper",
            files: &[
                ("tests/helpers.py", "def check(x):\n    assert x\n"),
                ("testing/support.py", "def check(x):\n    verify_thing(x)\n"),
                (
                    "tests/test_a.py",
                    "from testing.support import check\n\ndef test_a():\n    check(1)\n",
                ),
            ],
            test: "tests/test_a.py",
            assertionless: false,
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

// @req(CP-57)
#[test]
fn an_ambiguous_module_is_abstained_on() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        &[
            ("a/util.py", "def f():\n    return 1\n"),
            ("b/util.py", "def f():\n    return 2\n"),
            (
                "tests/test_u.py",
                "import util\n\ndef test_u():\n    assert util.f() == 1\n",
            ),
        ],
    );
    let r = index_json(dir.path());
    let reasons: Vec<&str> = r["abstentions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["reason"].as_str().unwrap())
        .collect();
    assert_eq!(reasons, ["ambiguous module"]);
}

// @req(CP-57)
#[test]
fn impact_follows_reexports_parent_conftests_and_transitive_abstentions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(
        root,
        &[
            (
                "src/math.ts",
                "export function add(a: number, b: number) { return a + b; }\n",
            ),
            ("src/index.ts", "export { add } from './math';\n"),
            (
                "test/add.test.ts",
                "import { add } from '../src';\n\ntest('add', () => {\n  expect(add(1, 2)).toBe(3);\n});\n",
            ),
            (
                "py/tests/conftest.py",
                "import pytest\n\n@pytest.fixture\ndef value():\n    return 1\n",
            ),
            (
                "py/tests/unit/test_v.py",
                "def test_v(value):\n    assert value == 1\n",
            ),
            (
                "app/loader.py",
                "import importlib\n\ndef load(name):\n    return importlib.import_module('plugins.' + name)\n",
            ),
            ("plugins/fast.py", "def run():\n    return 1\n"),
            (
                "tests/test_loader.py",
                "from app.loader import load\n\ndef test_load():\n    assert load('fast').run() == 1\n",
            ),
        ],
    );
    git(root, &["init", "-q"]);
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "base"]);
    write(
        root,
        &[
            (
                "src/math.ts",
                "export function add(a: number, b: number) { return b + a; }\n",
            ),
            (
                "py/tests/conftest.py",
                "import pytest\n\n@pytest.fixture\ndef value():\n    return 2\n",
            ),
            ("plugins/fast.py", "def run():\n    return 2\n"),
        ],
    );
    let r = impact(root);
    let sel = selected(&r);
    for t in [
        "test/add.test.ts",
        "py/tests/unit/test_v.py",
        "tests/test_loader.py",
    ] {
        assert!(sel.iter().any(|s| s == t), "{t} not selected: {r}");
    }
    assert_eq!(r["everything"], false);
}
