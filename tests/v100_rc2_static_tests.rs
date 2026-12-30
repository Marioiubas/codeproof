//! 1.0.0-rc.2: regressions for the follow-up audit of rc.1 (CP-70), static
//! analysis: which files are read, which declarations are tests, and which
//! assertions count.

use codeproof::analyzer::analyze_source;
use codeproof::language::Language;
use codeproof::model::{FileAnalysis, FindingKind};
use std::path::Path;

fn count(a: &FileAnalysis, kind: FindingKind) -> usize {
    a.findings.iter().filter(|f| f.kind == kind).count()
}

/// Analyses a test file holding one test.
fn one_test(path: &str, lang: Language, src: &str) -> FileAnalysis {
    let a = analyze_source(path, lang, src).unwrap();
    assert_eq!(a.tests.len(), 1, "one test expected in:\n{src}\n{a:#?}");
    a
}

fn analyze_repo(root: &Path) -> Vec<FileAnalysis> {
    let (config, _) = codeproof::config::CodeProofConfig::load(root, None).unwrap();
    codeproof::analyzer::analyze_repo(root, &config).unwrap().1
}

fn repo(files: &[(&str, &[u8])]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("codeproof.toml"),
        "[project]\nname = \"p\"\n",
    )
    .unwrap();
    for (path, bytes) in files {
        let p = dir.path().join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }
    dir
}

fn git(root: &Path, args: &[&str]) {
    assert!(
        std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(root)
            .output()
            .unwrap()
            .status
            .success(),
        "git {args:?}"
    );
}

const VACUOUS_PY: &[u8] = b"def test_nothing():\n    compute()\n";

// ---------------------------------------------------------------------
// S1. An ignore pattern cannot hide a committed file.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn s1_a_tracked_file_is_analysed_whatever_the_ignore_files_say() {
    let dir = repo(&[
        ("tests/test_a.py", VACUOUS_PY),
        ("tests/test_b.py", VACUOUS_PY),
        ("build/test_gen.py", VACUOUS_PY),
    ]);
    let root = dir.path();
    git(root, &["init", "-q"]);
    git(root, &["add", "tests", "codeproof.toml"]);
    git(root, &["commit", "-qm", "a"]);
    std::fs::write(root.join(".gitignore"), "tests/test_a.py\nbuild/\n").unwrap();
    std::fs::write(root.join(".ignore"), "tests/test_b.py\n").unwrap();
    let seen: Vec<String> = analyze_repo(root).into_iter().map(|a| a.path).collect();
    assert!(seen.contains(&"tests/test_a.py".to_string()), "{seen:?}");
    assert!(seen.contains(&"tests/test_b.py".to_string()), "{seen:?}");
    // Control: an untracked build output stays ignored.
    assert!(!seen.iter().any(|p| p.starts_with("build/")), "{seen:?}");
}

// ---------------------------------------------------------------------
// S3. UTF-16 is read; anything else with NULs is reported, not scanned.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn s3_utf16_sources_are_decoded_and_nul_bytes_are_reported() {
    let text = String::from_utf8(VACUOUS_PY.to_vec()).unwrap();
    let encode = |order: fn(u16) -> [u8; 2]| -> Vec<u8> {
        std::iter::once(0xFEFF)
            .chain(text.encode_utf16())
            .flat_map(order)
            .collect()
    };
    let (le, be) = (encode(u16::to_le_bytes), encode(u16::to_be_bytes));
    let dir = repo(&[
        ("tests/test_le.py", &le),
        ("tests/test_be.py", &be),
        ("tests/test_nul.py", b"def test_x():\n    f()\0\n"),
    ]);
    let all = analyze_repo(dir.path());
    let of = |p: &str| all.iter().find(|a| a.path == p).unwrap();
    for p in ["tests/test_le.py", "tests/test_be.py"] {
        assert!(of(p).unanalyzed.is_none(), "{:?}", of(p).unanalyzed);
        assert_eq!(count(of(p), FindingKind::AssertionlessTest), 1, "{p}");
    }
    let why = of("tests/test_nul.py").unanalyzed.as_deref().unwrap();
    assert!(why.contains("NUL"), "{why}");
}

// ---------------------------------------------------------------------
// S8. A linked source that is not followed is reported.
// ---------------------------------------------------------------------

// @req(CP-70)
#[cfg(unix)]
#[test]
fn s8_a_symlinked_source_outside_the_tree_is_reported() {
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("test_x.py"), VACUOUS_PY).unwrap();
    let dir = repo(&[("tests/test_real.py", VACUOUS_PY)]);
    let link = |target: &Path, name: &str| {
        std::os::unix::fs::symlink(target, dir.path().join("tests").join(name)).unwrap();
    };
    link(&outside.path().join("test_x.py"), "test_x.py");
    link(Path::new("test_real.py"), "test_alias.py");
    link(Path::new("someone@host.1"), ".#test_real.py");
    let missed: Vec<String> = analyze_repo(dir.path())
        .into_iter()
        .filter(|a| a.unanalyzed.is_some())
        .map(|a| a.path)
        .collect();
    assert_eq!(missed, ["tests/test_x.py"]);
}

// ---------------------------------------------------------------------
// S4. An extended or renamed `test` still declares tests.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn s4_extended_and_renamed_test_functions_declare_tests() {
    for head in [
        "import { test as base } from '@playwright/test';\nconst test = base.extend({});\n",
        "import { test as it2 } from 'vitest';\nconst test = it2;\n",
        "import { test } from './fixtures';\n",
    ] {
        let src = format!("{head}test('adds', async () => {{ add(1, 2); }});\n");
        let a = one_test("tests/a.spec.ts", Language::TypeScript, &src);
        assert_eq!(
            count(&a, FindingKind::AssertionlessTest),
            1,
            "{src}\n{a:#?}"
        );
    }
    // A project function that only shares a prefixed name is a call.
    let a = analyze_source(
        "tests/a.spec.ts",
        Language::TypeScript,
        "import { fit } from './model';\nfit('curve', () => { add(1, 2); });\n",
    )
    .unwrap();
    assert!(a.tests.is_empty(), "{a:#?}");
}

// ---------------------------------------------------------------------
// S5. An assertion that cannot fail the test is not an oracle.
// ---------------------------------------------------------------------

/// Every body in `inert` leaves the test without an oracle; every one in
/// `live` keeps it. `wrap` puts a body into a test.
fn oracles(path: &str, lang: Language, wrap: &str, inert: &[&str], live: &[&str]) {
    for (bodies, want) in [(inert, 1), (live, 0)] {
        for body in bodies {
            let src = wrap.replace("BODY", body);
            let a = one_test(path, lang, &src);
            assert_eq!(
                count(&a, FindingKind::AssertionlessTest),
                want,
                "{src}\n{:#?}",
                a.findings
            );
        }
    }
}

// @req(CP-70)
#[test]
fn s5_python_assertions_that_cannot_fail_the_test() {
    oracles(
        "tests/test_a.py",
        Language::Python,
        "from contextlib import suppress\nfrom src.calc import add\n\ndef test_a():\n    BODY\n",
        &[
            "add(1, 2)\n    return\n    assert add(1, 2) == 3",
            "if False:\n        assert add(1, 2) == 3",
            "for x in []:\n        assert add(x, 2) == 3",
            "try:\n        assert add(1, 2) == 3\n    except Exception:\n        print('x')",
            "with suppress(AssertionError):\n        assert add(1, 2) == 3",
            "def check():\n        assert add(1, 2) == 3",
        ],
        &[
            "assert add(1, 2) == 3",
            "if add(0, 1):\n        return\n    assert add(1, 2) == 3",
            "for x in [1]:\n        assert add(x, 2) == 3",
            "try:\n        assert add(1, 2) == 3\n    except ValueError:\n        print('x')",
            "try:\n        assert add(1, 2) == 3\n    except AssertionError:\n        raise",
            "def check():\n        assert add(1, 2) == 3\n    check()",
        ],
    );
}

// @req(CP-70)
#[test]
fn s5_javascript_assertions_that_cannot_fail_the_test() {
    oracles(
        "tests/a.test.ts",
        Language::TypeScript,
        "import { add } from '../src/calc';\nit('a', async () => { BODY });\n",
        &[
            "add(1, 2); return; expect(add(1, 2)).toBe(3);",
            "if (false) { expect(add(1, 2)).toBe(3); }",
            "[].forEach((x) => { expect(add(x, 2)).toBe(3); });",
            "try { expect(add(1, 2)).toBe(3); } catch (e) { console.log(e); }",
            "await run().then(() => { expect(add(1, 2)).toBe(3); }).catch(() => {});",
            "const check = () => { expect(add(1, 2)).toBe(3); };",
        ],
        &[
            "expect(add(1, 2)).toBe(3);",
            "[1].forEach((x) => { expect(add(x, 2)).toBe(3); });",
            "try { expect(add(1, 2)).toBe(3); } catch (e) { throw e; }",
            "await run().then(() => { expect(add(1, 2)).toBe(3); });",
            "const check = () => { expect(add(1, 2)).toBe(3); }; check();",
        ],
    );
}

// @req(CP-70)
#[test]
fn s5_jvm_and_dotnet_assertions_that_cannot_fail_the_test() {
    oracles(
        "src/test/java/ATest.java",
        Language::Java,
        "class ATest {\n  @Test void a() { BODY }\n}\n",
        &[
            "if (false) { assertEquals(3, Calc.add(1, 2)); }",
            "try { assertEquals(3, Calc.add(1, 2)); } catch (Throwable t) { log(t); }",
            "assumeTrue(false); assertEquals(3, Calc.add(1, 2));",
        ],
        &[
            "assertEquals(3, Calc.add(1, 2));",
            // An AssertionError is not an Exception.
            "try { assertEquals(3, Calc.add(1, 2)); } catch (Exception t) { log(t); }",
            "assumeTrue(isLinux()); assertEquals(3, Calc.add(1, 2));",
        ],
    );
    oracles(
        "src/test/kotlin/ATest.kt",
        Language::Kotlin,
        "class ATest {\n  @Test fun a() { BODY }\n}\n",
        &[
            "if (false) { assertEquals(3, add(1, 2)) }",
            "try { assertEquals(3, add(1, 2)) } catch (t: Throwable) { log(t) }",
            "runCatching { assertEquals(3, add(1, 2)) }",
        ],
        &[
            "assertEquals(3, add(1, 2))",
            "runCatching { assertEquals(3, add(1, 2)) }.getOrThrow()",
        ],
    );
    oracles(
        "tests/ATests.cs",
        Language::CSharp,
        "using Xunit;\npublic class ATests {\n  [Fact] public void A() { BODY }\n}\n",
        &[
            "if (false) { Assert.Equal(3, Calc.Add(1, 2)); }",
            "try { Assert.Equal(3, Calc.Add(1, 2)); } catch (Exception e) { Log(e); }",
        ],
        &[
            "Assert.Equal(3, Calc.Add(1, 2));",
            "try { Assert.Equal(3, Calc.Add(1, 2)); } catch (Exception e) { throw; }",
        ],
    );
}

// @req(CP-70)
#[test]
fn s5_go_rust_and_ruby_assertions_that_cannot_fail_the_test() {
    oracles(
        "calc_test.go",
        Language::Go,
        "package calc\nimport \"testing\"\nfunc TestA(t *testing.T) {\n\tBODY\n}\n",
        &[
            "Add(1, 2)\n\treturn\n\tif Add(1, 2) != 3 { t.Fatal(\"x\") }",
            "if false { t.Fatal(\"x\") }",
            "_ = func() { t.Fatal(\"x\") }",
        ],
        &[
            "if Add(1, 2) != 3 { t.Fatal(\"x\") }",
            "for _, c := range cases { if Add(c.a, 2) != 3 { t.Fatal(\"x\") } }",
        ],
    );
    oracles(
        "tests/a.rs",
        Language::Rust,
        "use calc::add;\n#[test]\nfn a() { BODY }\n",
        &[
            "if false { assert_eq!(add(1, 2), 3); }",
            "let _ = std::panic::catch_unwind(|| { assert_eq!(add(1, 2), 3); });",
        ],
        &[
            "assert_eq!(add(1, 2), 3);",
            "for x in [1] { assert_eq!(add(x, 2), 3); }",
        ],
    );
    oracles(
        "spec/a_spec.rb",
        Language::Ruby,
        "RSpec.describe Calc do\n  it 'a' do\n    BODY\n  end\nend\n",
        &[
            "if false\n      expect(add(1, 2)).to eq 3\n    end",
            "begin\n      expect(add(1, 2)).to eq 3\n    rescue Exception => e\n      puts e\n    end",
        ],
        &[
            "expect(add(1, 2)).to eq 3",
            // A bare rescue does not catch an expectation failure.
            "begin\n      expect(add(1, 2)).to eq 3\n    rescue => e\n      puts e\n    end",
        ],
    );
}

// ---------------------------------------------------------------------
// S6. A skip under a condition that is a literal is unconditional.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn s6_a_literal_skip_condition_is_no_condition() {
    let py = |mark: &str| {
        format!("import pytest, unittest\n\n@{mark}\ndef test_a():\n    assert add(1, 2) == 3\n")
    };
    let js = |call: &str| format!("{call} => {{ expect(add(1, 2)).toBe(3); }});\n");
    let go = |cond: &str| {
        format!(
            "package calc\nimport \"testing\"\nfunc TestA(t *testing.T) {{\n\tif {cond} {{ t.Skip(\"x\") }}\n\tif Add(1, 2) != 3 {{ t.Fatal(\"x\") }}\n}}\n"
        )
    };
    let (p, j, g) = (Language::Python, Language::TypeScript, Language::Go);
    let (pf, jf, gf) = ("tests/test_a.py", "tests/a.test.ts", "calc_test.go");
    for (path, lang, src, skipped) in [
        (pf, p, py("pytest.mark.skipif(True, reason='x')"), true),
        (pf, p, py("unittest.skipIf(True, 'x')"), true),
        (pf, p, py("unittest.skipUnless(False, 'x')"), true),
        (pf, p, py("pytest.mark.skipif(True if W else False)"), false),
        (
            pf,
            p,
            py("pytest.mark.skipif(sys.platform == 'win32', reason='True')"),
            false,
        ),
        (jf, j, js("it.skipIf(true)('a', ()"), true),
        (jf, j, js("it.runIf(false)('a', ()"), true),
        (jf, j, js("it.skipIf(onCi)('a', ()"), false),
        (jf, j, js("test('a', { skip: true }, ()"), true),
        (jf, j, js("test('a', { skip: 'later' }, ()"), true),
        (jf, j, js("test('a', { skip: false }, ()"), false),
        (gf, g, go("true"), true),
        (gf, g, go("testing.Short()"), false),
    ] {
        let a = one_test(path, lang, &src);
        assert_eq!(a.tests[0].skipped, skipped, "{src}");
        assert_eq!(
            count(&a, FindingKind::SkippedTest),
            usize::from(skipped),
            "{src}\n{:#?}",
            a.findings
        );
    }
}

// ---------------------------------------------------------------------
// S7. A test lost to a syntax error makes its file incomplete.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn s7_a_test_the_grammar_cannot_parse_is_reported() {
    let guard = |g: &str| {
        let text = format!(
            "class A {{ fun h(z: Any) = when (z) {{ is Int {g} -> 1\n else -> 2 }}\n @Test fun t() {{ add(1, 2) }} }}\n"
        );
        analyze_source("src/test/kotlin/ATest.kt", Language::Kotlin, &text).unwrap()
    };
    // A guard was such a loss until 1.0.0-rc.4.
    assert_eq!(guard("if z > 1").tests.len(), 1);
    let a = guard("&&");
    assert!(a.tests.is_empty(), "the grammar still loses it: {a:#?}");
    let why = a.unanalyzed.expect("the file is not fully analysed");
    assert!(why.contains("line 3"), "{why}");
    // Controls: parsed, and a syntax error that holds no test.
    for src in [
        "class A { @Test fun t() { assertEquals(3, add(1, 2)) } }\n",
        "class A { @Test fun t() { assertEquals(3, add(1, 2)) } }\nfun h(z: Any) = when (z) { is Int if z > 1 -> 1\n else -> 2 }\n",
    ] {
        let a = analyze_source("src/test/kotlin/ATest.kt", Language::Kotlin, src).unwrap();
        assert_eq!(a.tests.len(), 1, "{src}");
        assert!(a.unanalyzed.is_none(), "{src}: {:?}", a.unanalyzed);
    }
}

// ---------------------------------------------------------------------
// S9. Assertions of common libraries count.
// ---------------------------------------------------------------------

/// No CP003 and no CP012 for these test bodies.
fn library_checks(path: &str, lang: Language, wrap: &str, bodies: &[&str]) {
    for body in bodies {
        let src = wrap.replace("BODY", body);
        let a = one_test(path, lang, &src);
        for kind in [
            FindingKind::AssertionlessTest,
            FindingKind::IgnoredProductionReturn,
        ] {
            assert_eq!(count(&a, kind), 0, "{src}\n{:#?}", a.findings);
        }
    }
    let bare = analyze_source(path, lang, &wrap.replace("BODY", "add(1, 2);")).unwrap();
    assert_eq!(count(&bare, FindingKind::AssertionlessTest), 1, "control");
}

// @req(CP-70)
#[test]
fn s9_library_assertions_are_recognised() {
    library_checks(
        "tests/test_a.py",
        Language::Python,
        "import numpy as np\nimport pytest\nfrom numpy.testing import assert_allclose\nfrom pandas.testing import assert_frame_equal as same\nfrom src.calc import add\n\ndef test_a():\n    BODY\n",
        &[
            "assert_allclose(add(1, 2), 3)",
            "same(add(1, 2), 3)",
            "np.testing.assert_allclose(add(1, 2), 3)",
            "with pytest.warns(UserWarning):\n        add(1, 2)",
        ],
    );
    library_checks(
        "tests/a.rs",
        Language::Rust,
        "use calc::*;\n#[test]\nfn a() { BODY }\n",
        &[
            "Command::cargo_bin(\"x\").unwrap().arg(\"a\").assert().success().stdout(\"hi\");",
            "let mut m = MockStore::new(); m.expect_save().times(1).returning(|| 1); run(&m);",
        ],
    );
    library_checks(
        "src/test/java/ATest.java",
        Language::Java,
        "class ATest {\n  @Test void a() throws Exception { BODY }\n}\n",
        &[
            "mockMvc.perform(get(\"/\")).andExpect(status().isOk());",
            "given().when().get(\"/\").then().statusCode(200);",
            "await().until(() -> Calc.add(1, 2) == 3);",
        ],
    );
    library_checks(
        "tests/a.test.ts",
        Language::TypeScript,
        "import { add } from '../src/calc';\nit('a', async () => { BODY });\n",
        &[
            "expect.soft(add(1, 2)).toBe(3);",
            "await expect.poll(() => add(1, 2)).toBe(3);",
            "cy.get('a').should('be.visible');",
        ],
    );
    library_checks(
        "calc_test.go",
        Language::Go,
        "package calc\nimport \"testing\"\nfunc TestA(t *testing.T) {\n\tBODY\n}\n",
        &[
            "c := qt.New(t); c.Assert(Add(1, 2), qt.Equals, 3)",
            "is := is.New(t); is.Equal(Add(1, 2), 3)",
        ],
    );
}

// @req(CP-70)
#[test]
fn s9_names_alone_are_not_library_assertions() {
    // A local `assert_close` that checks nothing, a soft tautology, a mock
    // expectation that allows no call, and unrelated `statusCode`/`until`.
    for (path, lang, src) in [
        (
            "tests/test_a.py",
            Language::Python,
            "from helpers.testing import assert_close\n\ndef test_a():\n    assert_close(add(1, 2))\n",
        ),
        (
            "tests/a.test.ts",
            Language::TypeScript,
            "it('a', () => { expect.soft(true).toBe(true); });\n",
        ),
        (
            "calc_test.go",
            Language::Go,
            "package calc\nimport \"testing\"\nfunc TestA(t *testing.T) {\n\tm.EXPECT().Save(1).AnyTimes()\n}\n",
        ),
        (
            "src/test/java/ATest.java",
            Language::Java,
            "class ATest {\n  @Test void a() { response.statusCode(200); queue.until(5); }\n}\n",
        ),
    ] {
        let a = one_test(path, lang, src);
        assert_eq!(
            count(&a, FindingKind::AssertionlessTest),
            1,
            "{src}\n{:#?}",
            a.findings
        );
    }
}

// ---------------------------------------------------------------------
// S10. Mocha's `test/` directory is test code; `src/**/test` may ship.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn s10_files_in_a_package_test_directory_are_test_code() {
    for (path, want) in [
        ("test/helpers.js", true),
        ("packages/a/test/setup.ts", true),
        (
            "src/test/utils.ts",
            Language::is_test_file(Path::new("src/test/utils.ts")),
        ),
        ("src/widgets/test/panel.ts", false),
        ("lib/latest/x.js", false),
        ("django/test/client.py", false),
    ] {
        assert_eq!(Language::is_test_file(Path::new(path)), want, "{path}");
    }
}

// ---------------------------------------------------------------------
// S11. A length is never negative.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn s11_a_length_compared_with_zero_is_a_tautology() {
    for (path, lang, src, want) in [
        (
            "tests/test_a.py",
            Language::Python,
            "def test_a():\n    assert len(f()) >= 0\n",
            1,
        ),
        (
            "tests/test_a.py",
            Language::Python,
            "def test_a():\n    assert len(f()) > 0\n",
            0,
        ),
        (
            "tests/test_a.py",
            Language::Python,
            "def test_a():\n    assert len(f()) - 3 >= 0\n",
            0,
        ),
        (
            "tests/a.rs",
            Language::Rust,
            "#[test]\nfn a() { assert!(f().len() >= 0); }\n",
            1,
        ),
        (
            "tests/a.rs",
            Language::Rust,
            "#[test]\nfn a() { assert!(f().len() >= 1); }\n",
            0,
        ),
        (
            "tests/a.test.ts",
            Language::TypeScript,
            "it('a', () => { expect(f().length).toBeGreaterThanOrEqual(0); });\n",
            1,
        ),
        (
            "tests/a.test.ts",
            Language::TypeScript,
            "it('a', () => { expect(f().length).toBeGreaterThanOrEqual(1); });\n",
            0,
        ),
        (
            "tests/a.test.ts",
            Language::TypeScript,
            "it('a', () => { expect(f().total).toBeGreaterThanOrEqual(0); });\n",
            0,
        ),
    ] {
        let a = one_test(path, lang, src);
        assert_eq!(
            count(&a, FindingKind::TautologicalAssertion),
            want,
            "{src}\n{:#?}",
            a.findings
        );
    }
}

// ---------------------------------------------------------------------
// The review of these fixes: undecided is not proof that nothing is checked.
// ---------------------------------------------------------------------

// @req(CP-70)
#[test]
fn review_a_handler_that_hands_the_error_on_does_not_drop_it() {
    oracles(
        "tests/a.test.ts",
        Language::TypeScript,
        "import { add, on } from '../src/calc';\nit('a', async () => { BODY });\n",
        &[
            "try { expect(add(1, 2)).toBe(3); } catch (e) { console.error('x', e); }",
            "try { expect(add(1, 2)).toBe(3); } catch (e) { return; }",
            "let n = 0; try { expect(add(1, 2)).toBe(3); } catch (e) { n = 1; }",
            "await run().then(() => { expect(add(1, 2)).toBe(3); }).catch((e) => { logger.warn(e); });",
        ],
        &[
            "let err; try { expect(add(1, 2)).toBe(3); } catch (e) { err = e; } if (err) throw err;",
            "let bad = false; try { expect(add(1, 2)).toBe(3); } catch (e) { bad = true; } if (bad) throw new Error('x');",
            "await new Promise((res, rej) => on(() => { try { expect(add(1, 2)).toBe(3); res(); } catch (err) { rej(err); } }));",
            "await new Promise((res, finish) => run().then(() => { expect(add(1, 2)).toBe(3); }).catch((e) => finish(e)));",
            "await poll(() => { try { expect(add(1, 2)).toBe(3); return true; } catch (e) { return false; } });",
        ],
    );
    oracles(
        "tests/test_a.py",
        Language::Python,
        "from src.calc import add\n\ndef test_a():\n    BODY\n",
        &["try:\n        assert add(1, 2) == 3\n    except Exception as e:\n        print(e)"],
        &[
            "errors = []\n    try:\n        assert add(1, 2) == 3\n    except Exception as e:\n        errors.append(e)\n    if errors:\n        raise errors[0]",
            "failed = False\n    try:\n        assert add(1, 2) == 3\n    except AssertionError:\n        failed = True\n    if failed:\n        raise RuntimeError('x')",
            "try:\n        assert add(1, 2) == 3\n    except Exception as e:\n        future.set_exception(e)",
            // The test expects `add` to fail, and fails by itself if not.
            "try:\n        assert add(1, 2) == 4\n    except AssertionError:\n        return\n    raise RuntimeError('did not fail')",
            // Called through `locals()`.
            "def case_a():\n        assert add(1, 2) == 3\n    for name, case in list(locals().items()):\n        case()",
        ],
    );
    oracles(
        "src/test/java/ATest.java",
        Language::Java,
        "class ATest {\n  @Test void a() { BODY }\n}\n",
        &[
            "try { assertEquals(3, Calc.add(1, 2)); } catch (Throwable t) { t.printStackTrace(); }",
            // Nobody reads it (since 1.0.0-rc.13).
            "Throwable[] err = new Throwable[1]; try { assertEquals(3, Calc.add(1, 2)); } catch (Throwable t) { err[0] = t; }",
        ],
        &[
            "Throwable[] err = new Throwable[1]; try { assertEquals(3, Calc.add(1, 2)); } catch (Throwable t) { err[0] = t; } if (err[0] != null) throw new Error(err[0]);",
            "pool.submit(() -> { try { assertEquals(3, Calc.add(1, 2)); } catch (Throwable t) { done.completeExceptionally(t); } });",
            "waitFor(() -> { try { assertEquals(3, Calc.add(1, 2)); return true; } catch (Throwable t) { return false; } });",
        ],
    );
    oracles(
        "src/test/kotlin/ATest.kt",
        Language::Kotlin,
        "class ATest {\n  @Test fun a() { BODY }\n}\n",
        &["try { assertEquals(3, add(1, 2)) } catch (t: Throwable) { println(t) }"],
        &[
            "try { assertEquals(3, add(1, 2)) } catch (t: Throwable) { deferred.finish(t) }",
            "waitFor { try { assertEquals(3, add(1, 2)); true } catch (t: Throwable) { false } }",
        ],
    );
    oracles(
        "tests/ATests.cs",
        Language::CSharp,
        "using Xunit;\npublic class ATests {\n  [Fact] public void A() { BODY }\n}\n",
        &["try { Assert.Equal(3, Calc.Add(1, 2)); } catch (Exception e) { Console.WriteLine(e); }"],
        &["try { Assert.Equal(3, Calc.Add(1, 2)); } catch (Exception e) { tcs.SetException(e); }"],
    );
    oracles(
        "spec/a_spec.rb",
        Language::Ruby,
        "RSpec.describe Calc do\n  it 'a' do\n    BODY\n  end\nend\n",
        // Nobody reads it (since 1.0.0-rc.13).
        &[
            "begin\n      expect(add(1, 2)).to eq 3\n    rescue Exception => e\n      queue << e\n    end",
        ],
        &[
            "begin\n      expect(add(1, 2)).to eq 3\n    rescue Exception => e\n      queue << e\n    end\n    raise queue.pop unless queue.empty?",
            "begin\n      expect(add(1, 2)).to eq 3\n    rescue Exception\n      sleep 1\n      retry\n    end",
        ],
    );
}

// @req(CP-70)
#[test]
fn review_a_statement_the_build_may_drop_does_not_end_the_test() {
    oracles(
        "tests/a.rs",
        Language::Rust,
        "use calc::add;\n#[test]\nfn a() { BODY }\n",
        &[
            "return; assert_eq!(add(1, 2), 3);",
            "std::panic::catch_unwind(|| { assert_eq!(add(1, 2), 3); });",
            "let mut m = MockStore::new(); m.expect_save().times(0..).returning(|| 1); run(&m);",
            "e.compile_fail(\"x\");",
        ],
        &[
            "#[cfg(miri)] return; assert_eq!(add(1, 2), 3);",
            "let r = retry(|| { std::panic::catch_unwind(|| { assert_eq!(add(1, 2), 3); }) }); r.unwrap();",
            "let mut m = MockStore::new(); m.expect_save().times(1..).returning(|| 1); run(&m);",
            "let t = trybuild::TestCases::new(); t.compile_fail(\"tests/ui/*.rs\");",
        ],
    );
    // `t.skip()` ends a Vitest test, and nothing in these runners.
    for (import, want) in [
        ("import { test } from 'vitest';", 1),
        ("import test from 'node:test';", 0),
        ("const test = require('tape');", 0),
        ("import test from \"ava\";", 0),
    ] {
        let src = format!(
            "{import}\ntest('a', (t) => {{ t.skip('later'); expect(add(1, 2)).toBe(3); }});\n"
        );
        let a = one_test("tests/a.test.ts", Language::TypeScript, &src);
        assert_eq!(count(&a, FindingKind::AssertionlessTest), want, "{src}");
    }
}

// @req(CP-70)
#[test]
fn review_only_an_expectation_that_can_fail_is_an_oracle() {
    oracles(
        "calc_test.go",
        Language::Go,
        "package calc\nimport \"testing\"\nfunc TestA(t *testing.T) {\n\tBODY\n}\n",
        &[
            "m := NewMockStore(ctrl)\n\tm.EXPECT().Get(\"a\").\n\t\tMinTimes(0).MaxTimes(5)\n\tRun(m)",
            "m := NewMockStore(t)\n\tm.EXPECT().Get(\"a\").Return(1).Maybe()\n\tRun(m)",
            "m := &MockStore{}\n\tm.EXPECT().Get(\"a\").Return(1)\n\tRun(m)",
        ],
        &[
            "m := NewMockStore(ctrl)\n\tm.EXPECT().Get(\"a\").\n\t\tMinTimes(1)\n\tRun(m)",
            "m := NewMockStore(t)\n\tm.EXPECT().Get(\"a\").Return(1)\n\tRun(m)",
            "m := &MockStore{}\n\tm.EXPECT().Get(\"a\").Return(1)\n\tRun(m)\n\tm.AssertExpectations(t)",
        ],
    );
    // NUnit records a failed assertion although the exception is caught; its
    // `using` may be a global one.
    for (attribute, want) in [("Test", 0), ("Fact", 1)] {
        let src = format!(
            "public class ATests {{\n  [{attribute}] public void A() {{ try {{ Assert.That(Calc.Add(1, 2), Is.EqualTo(3)); }} catch (Exception) {{ Dump(); }} }}\n}}\n"
        );
        let a = one_test("tests/ATests.cs", Language::CSharp, &src);
        assert_eq!(count(&a, FindingKind::AssertionlessTest), want, "{src}");
    }
    // Comments between imported names.
    let src = "from numpy.testing import (\n    assert_equal,  # exact\n    assert_allclose,  # close\n)\n\ndef test_a():\n    assert_allclose(add(1, 2), 3)\n";
    let a = one_test("tests/test_a.py", Language::Python, src);
    assert_eq!(count(&a, FindingKind::AssertionlessTest), 0, "{a:#?}");
}

// @req(CP-70)
#[test]
fn review_setup_projects_and_own_test_functions() {
    // Playwright: `setup(...)` prepares the run, it is no test.
    let src = "import { test as setup } from '@playwright/test';\nsetup('log in', async ({ page }) => { await page.goto('/'); });\n";
    let a = analyze_source("tests/auth.setup.ts", Language::TypeScript, src).unwrap();
    assert!(a.tests.is_empty(), "{a:#?}");
    // The project's own `test`, which does the comparing.
    for (helper, want) in [("expect(f()).toMatchSnapshot();", 0), ("f();", 1)] {
        let helper = format!(
            "import {{ test as base, expect }} from 'vitest';\nexport function test(name, f) {{ base(name, () => {{ {helper} }}); }}\n"
        );
        let dir = repo(&[
            ("src/parse.js", b"export function parse(x) { return [x]; }\n"),
            ("tests/utils.js", helper.as_bytes()),
            (
                "tests/parse.test.js",
                b"import { test } from './utils';\nimport { parse } from '../src/parse';\ntest('parses', () => parse('x'));\n",
            ),
        ]);
        let found: usize = analyze_repo(dir.path())
            .iter()
            .filter(|a| a.path.ends_with("parse.test.js"))
            .map(|a| count(a, FindingKind::AssertionlessTest))
            .sum();
        assert_eq!(found, want, "{helper}");
    }
}

// @req(CP-70)
#[test]
fn review_a_marker_in_a_comment_is_no_lost_test() {
    let kotlin = |middle: &str| {
        format!(
            "class ATest {{\n  @Test fun a() {{ assertEquals(3, add(1, 2)) }}\n{middle}\n  fun interface F<in T : @A Any> {{ fun x() }}\n}}\n"
        )
    };
    for (middle, lost) in [
        ("  // see @Test", None),
        ("  /* not a @Test */", None),
        ("  val s = \"@Test\"", None),
        ("  @Test fun b() { val x = @@@ 3 }", Some("line 3")),
    ] {
        let src = kotlin(middle);
        let a = analyze_source("src/test/kotlin/ATest.kt", Language::Kotlin, &src).unwrap();
        let why = a.unanalyzed.clone().unwrap_or_default();
        match lost {
            None => assert_eq!(why, "", "{src}"),
            Some(line) => assert!(why.contains(line), "{src}\n{why}"),
        }
    }
    // One test, several annotations: read once, reported once.
    let src = "class ATest {\n  @DisplayName(\"b\")\n  @Test\n  fun b() { assertEquals(3, add(1, 2)) }\n  fun interface F<in T : @A Any> { fun x() }\n}\n";
    let a = analyze_source("src/test/kotlin/ATest.kt", Language::Kotlin, src).unwrap();
    assert_eq!(a.unanalyzed, None, "{a:#?}");
}

// @req(CP-70)
#[test]
fn review_a_route_named_test_is_shipped_code() {
    for (path, want) in [
        ("test/helper.js", true),
        ("packages/x/test/helper.js", true),
        ("pages/test/index.tsx", false),
        ("app/test/config.js", false),
        ("src/routes/test/a.ts", false),
        ("pages/test/index.test.tsx", true),
    ] {
        assert_eq!(Language::is_test_file(Path::new(path)), want, "{path}");
    }
}

// @req(CP-70)
#[cfg(unix)]
#[test]
fn review_a_link_to_a_file_the_scan_leaves_out_is_reported() {
    let dir = repo(&[
        ("tests/test_a.py", VACUOUS_PY),
        ("local/test_b.py", VACUOUS_PY),
        (".gitignore", b"local/\n"),
    ]);
    let root = dir.path();
    git(root, &["init", "-q"]);
    std::os::unix::fs::symlink("test_a.py", root.join("tests/test_read.py")).unwrap();
    std::os::unix::fs::symlink("../local/test_b.py", root.join("tests/test_unread.py")).unwrap();
    let incomplete: Vec<_> = analyze_repo(root)
        .into_iter()
        .filter(|a| a.unanalyzed.is_some())
        .map(|a| a.path)
        .collect();
    assert_eq!(incomplete.len(), 1, "{incomplete:?}");
    assert!(incomplete[0].ends_with("test_unread.py"), "{incomplete:?}");
}

// @req(CP-70)
#[test]
fn review_a_line_that_must_not_be_reached_is_not_disconnected() {
    let cp009 = |path: &str, lang: Language, src: &str| {
        let a = analyze_source(path, lang, src).unwrap();
        count(&a, FindingKind::DisconnectedAssertion)
    };
    let js = |body: &str| format!("import app from '../src/app';\nit('a', () => {{ {body} }});\n");
    for (body, want) in [
        (
            "app.on(() => { assert(false); }); expect(app.run()).toBe(1);",
            0,
        ),
        ("assert(0); expect(app.run()).toBe(1);", 0),
        ("app.run(); expect(true).toBe(false);", 0),
        // Changing one property does not make the import a local value.
        ("app.proto.foo = () => 1; expect(app().foo()).toBe(1);", 0),
        ("const x = 1; app.run(); expect(x).toBe(1);", 1),
        ("app.run(); expect(1 + 1).toBe(2);", 1),
    ] {
        let src = js(body);
        assert_eq!(
            cp009("tests/a.test.ts", Language::TypeScript, &src),
            want,
            "{src}"
        );
    }
    let py = "from src.app import run\n\ndef test_a():\n    try:\n        run()\n        assert False\n    except ValueError as e:\n        assert e.code == 1\n";
    assert_eq!(cp009("tests/test_a.py", Language::Python, py), 0);
    let py = py.replace("assert False", "assert 2 == 3");
    assert_eq!(
        cp009("tests/test_a.py", Language::Python, &py),
        1,
        "control"
    );
}
