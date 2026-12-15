//! v0.30.0: Kotlin, C# and Ruby, framework packs, and per-test results
//! read from JUnit XML / CTRF / TRX / RSpec JSON files (CP-58).
//!
//! Each language case is a small repository scanned by the binary: the
//! findings it must report, and those it must not.
#![cfg(all(
    feature = "lang-kotlin",
    feature = "lang-csharp",
    feature = "lang-ruby"
))]

use std::fs;
use std::path::Path;
use std::process::Command;

fn bin() -> String {
    // `CODEPROOF_FIXTURE_BIN` scores another build on the same fixtures.
    std::env::var("CODEPROOF_FIXTURE_BIN")
        .unwrap_or_else(|_| env!("CARGO_BIN_EXE_codeproof").to_string())
}

fn write(root: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let p = root.join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
}

fn scan(root: &Path) -> Vec<(String, String, String)> {
    let out = Command::new(bin())
        .args(["--color", "never", "scan"])
        .arg(root)
        .args(["--format", "json", "--no-cache"])
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)));
    v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["kind"].as_str().unwrap().to_string(),
                f["file"].as_str().unwrap().to_string(),
                f["symbol"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect()
}

/// `(kind, file, symbol)` must be reported.
fn has(found: &[(String, String, String)], kind: &str, file: &str, symbol: &str) -> bool {
    found
        .iter()
        .any(|(k, f, s)| k == kind && f == file && s == symbol)
}

/// Nothing at all reported for `symbol` in `file`.
fn clean(found: &[(String, String, String)], file: &str, symbol: &str) -> bool {
    !found.iter().any(|(_, f, s)| f == file && s == symbol)
}

const KT_TEST: &str = r#"import org.junit.jupiter.api.Test
import org.junit.jupiter.api.Disabled
import kotlin.test.assertEquals

class CalcTest {
    @Test fun adds() { assertEquals(2, add(1, 1)) }
    @Test fun noAssert() { add(1, 1) }
    @Test @Disabled fun skipped() { assertEquals(2, add(1, 1)) }
    @Test fun taut() { val x = add(1, 1); assertEquals(x, x) }
    @Test fun viaHelper() { check(add(1, 1)) }
    @Test fun kotest() { add(1, 1) shouldBe 2 }
    @Test fun mocks() { val m = mockk<Repo>(); run(m); verify { m.save(any()) } }
    @Test fun chained() { assertThat(add(1, 1)).isEqualTo(2) }
    private fun check(v: Int) { assertTrue(v > 0) }
}
class CalcSpec : FunSpec({
    test("spec adds") { add(1, 1) shouldBe 2 }
    test("spec nothing") { add(1, 1) }
    xtest("spec off") { add(1, 1) shouldBe 2 }
})
"#;

const KT_MAIN: &str = r#"fun add(a: Int, b: Int): Int = a + b
fun later(): Int = TODO()
fun empty() {}
fun swallow() { try { risky() } catch (e: Exception) { } }
fun deliberate() { try { risky() } catch (ignored: Exception) { } }
fun explained() { try { risky() } catch (e: Exception) { /* optional cache */ } }
class Sink : Listener { override fun onEvent(e: Event) {} }
interface Port { fun open() {} }
"#;

// @req(CP-58)
#[test]
fn kotlin_junit_and_kotest() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        &[
            ("src/test/kotlin/CalcTest.kt", KT_TEST),
            ("src/main/kotlin/Calc.kt", KT_MAIN),
        ],
    );
    let f = scan(dir.path());
    let t = "src/test/kotlin/CalcTest.kt";
    let m = "src/main/kotlin/Calc.kt";
    assert!(clean(&f, t, "adds"));
    assert!(has(&f, "assertionless_test", t, "noAssert"));
    assert!(has(&f, "skipped_test", t, "skipped"));
    assert!(has(&f, "tautological_assertion", t, "taut"));
    assert!(
        clean(&f, t, "viaHelper"),
        "a private asserting helper counts"
    );
    assert!(clean(&f, t, "kotest"));
    assert!(clean(&f, t, "mocks"), "MockK `verify` is an assertion");
    assert!(clean(&f, t, "chained"));
    assert!(clean(&f, t, "spec adds"));
    assert!(has(&f, "assertionless_test", t, "spec nothing"));
    assert!(has(&f, "skipped_test", t, "spec off"));
    assert!(has(&f, "placeholder_impl", m, "later"));
    assert!(has(&f, "placeholder_impl", m, "empty"));
    assert!(has(&f, "swallowed_error", m, "swallow"));
    assert!(clean(&f, m, "deliberate"));
    assert!(clean(&f, m, "explained"));
    assert!(clean(&f, m, "onEvent"), "an override may be a no-op");
    assert!(
        clean(&f, m, "open"),
        "an interface default is not production code to flag"
    );
}

const CS_TEST: &str = r#"using Xunit;
public class CalcTests {
    [Fact] public void Adds() { Assert.Equal(2, Calc.Add(1, 1)); }
    [Fact] public void NoAssert() { Calc.Add(1, 1); }
    [Fact(Skip = "flaky")] public void Skipped() { Assert.Equal(2, Calc.Add(1, 1)); }
    [Fact] public void Taut() { var x = Calc.Add(1, 1); Assert.Equal(x, x); }
    [Fact] public void Fluent() { Calc.Add(1, 1).Should().Be(2); }
    [Fact] public void TautFluent() { var y = Calc.Add(1, 1); y.Should().Be(y); }
    [Test] public void Helper() { Check(Calc.Add(1, 1)); }
    [Test] [Ignore("later")] public void Ignored() { Assert.AreEqual(2, Calc.Add(1, 1)); }
    [Theory] [InlineData(1)] public void Param(int v) { Assert.True(v > 0); }
    [Fact] public void Moq() { var r = new Mock<IRepo>(); new Svc(r.Object).Run(); r.Verify(x => x.Save()); }
    [Fact] public async Task Throws() { await Assert.ThrowsAsync<ArgumentException>(() => Calc.Parse("")); }
    private void Check(int v) { Assert.True(v > 0); }
}
"#;

const CS_MAIN: &str = r#"public class Calc {
    public static int Add(int a, int b) { return a + b; }
    public int Later() { throw new NotImplementedException(); }
    public void Swallow() { try { Risky(); } catch (Exception) { } }
    public void Filtered() { try { Risky(); } catch (Exception e) when (e is IOException) { } }
    public void Empty() { }
    public override void OnEvent(Event e) { }
    public void Refuse() { throw new NotSupportedException("read-only collection"); }
}
public interface IPort { void Open(); }
"#;

// @req(CP-58)
#[test]
fn csharp_xunit_nunit_mstest() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        &[
            ("Billing.Tests/CalcTests.cs", CS_TEST),
            ("src/Billing/Calc.cs", CS_MAIN),
        ],
    );
    let f = scan(dir.path());
    let t = "Billing.Tests/CalcTests.cs";
    let m = "src/Billing/Calc.cs";
    assert!(clean(&f, t, "Adds"));
    assert!(has(&f, "assertionless_test", t, "NoAssert"));
    assert!(has(&f, "skipped_test", t, "Skipped"));
    assert!(has(&f, "tautological_assertion", t, "Taut"));
    assert!(clean(&f, t, "Fluent"));
    assert!(has(&f, "tautological_assertion", t, "TautFluent"));
    assert!(clean(&f, t, "Helper"));
    assert!(has(&f, "skipped_test", t, "Ignored"));
    assert!(clean(&f, t, "Param"));
    assert!(clean(&f, t, "Moq"));
    assert!(clean(&f, t, "Throws"));
    assert!(has(&f, "placeholder_impl", m, "Later"));
    assert!(has(&f, "swallowed_error", m, "Swallow"));
    assert!(
        clean(&f, m, "Filtered"),
        "an exception filter selects on purpose"
    );
    assert!(has(&f, "placeholder_impl", m, "Empty"));
    assert!(clean(&f, m, "OnEvent"));
    assert!(clean(&f, m, "Refuse"));
    assert!(clean(&f, m, "Add"));
}

const RB_SPEC: &str = r#"RSpec.describe Calc do
  it "adds" do
    expect(Calc.add(1, 1)).to eq(2)
  end
  it "asserts nothing" do
    Calc.add(1, 1)
  end
  xit "skipped" do
    expect(Calc.add(1, 1)).to eq(2)
  end
  it "pending"
  fit "focused" do
    expect(Calc.add(1, 1)).to eq(2)
  end
  it "tautology" do
    x = Calc.add(1, 1)
    expect(x).to eq(x)
  end
  it "via helper" do
    check_sum(Calc.add(1, 1))
  end
  it "raises" do
    expect { Calc.parse("") }.to raise_error(ArgumentError)
  end
  it "subject", skip: "later" do
    is_expected.to be_valid
  end
  xdescribe "off group" do
    it "inside" do
      expect(1).to eq(1)
    end
  end
  def check_sum(v)
    expect(v).to be > 0
  end
end
"#;

const RB_MINI: &str = r#"class CalcTest < Minitest::Test
  def test_add
    assert_equal 2, Calc.add(1, 1)
  end
  def test_nothing
    Calc.add(1, 1)
  end
  def test_skip
    skip "later"
    assert_equal 2, Calc.add(1, 1)
  end
  def test_taut
    assert true
  end
  def helper_not_a_test
    Calc.add(1, 1)
  end
end
"#;

const RB_LIB: &str = r##"class Calc
  def self.add(a, b)
    a + b
  end
  def later
    raise NotImplementedError, "TODO: implement"
  end
  def area
    raise NotImplementedError, "#{self.class} must implement area"
  end
  def swallow
    risky
  rescue StandardError
  end
  def optional
    require "oj"
  rescue LoadError
  end
  def explained
    risky
  rescue StandardError
    # the cache is optional
  end
end
"##;

// @req(CP-58)
#[test]
fn ruby_rspec_and_minitest() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        &[
            ("spec/calc_spec.rb", RB_SPEC),
            ("test/calc_test.rb", RB_MINI),
            ("lib/calc.rb", RB_LIB),
        ],
    );
    let f = scan(dir.path());
    let s = "spec/calc_spec.rb";
    let t = "test/calc_test.rb";
    let l = "lib/calc.rb";
    assert!(clean(&f, s, "adds"));
    assert!(has(&f, "assertionless_test", s, "asserts nothing"));
    assert!(has(&f, "skipped_test", s, "skipped"));
    assert!(has(&f, "skipped_test", s, "pending"));
    assert!(has(&f, "focused_test", s, "focused"));
    assert!(has(&f, "tautological_assertion", s, "tautology"));
    assert!(clean(&f, s, "via helper"));
    assert!(clean(&f, s, "raises"));
    assert!(
        has(&f, "skipped_test", s, "subject"),
        "`skip:` metadata skips"
    );
    assert!(
        has(&f, "skipped_test", s, "inside"),
        "a test in `xdescribe` is skipped"
    );
    assert!(clean(&f, t, "test_add"));
    assert!(has(&f, "assertionless_test", t, "test_nothing"));
    assert!(has(&f, "skipped_test", t, "test_skip"));
    assert!(has(&f, "tautological_assertion", t, "test_taut"));
    assert!(
        clean(&f, t, "helper_not_a_test"),
        "only `test_*` methods are tests"
    );
    assert!(has(&f, "placeholder_impl", l, "later"));
    assert!(
        clean(&f, l, "area"),
        "a bare abstract method is not a placeholder"
    );
    let swallowed: Vec<_> = f
        .iter()
        .filter(|(k, file, s)| k == "swallowed_error" && file == l && s == "swallow")
        .collect();
    assert_eq!(swallowed.len(), 1, "reported once: {f:?}");
    assert!(
        clean(&f, l, "optional"),
        "`rescue LoadError` is an optional dependency"
    );
    assert!(clean(&f, l, "explained"));
}

// @req(CP-58)
#[test]
fn test_file_conventions_for_new_languages() {
    use codeproof::language::Language;
    let is = |p: &str| Language::is_test_file(Path::new(p));
    for p in [
        "src/test/kotlin/CalcTest.kt",
        "app/src/jvmTest/kotlin/Calc.kt",
        "lib/CalcSpec.kt",
        "Billing.Tests/Calc.cs",
        "src/Billing.UnitTests/Calc.cs",
        "src/CalcTests.cs",
        "spec/calc_spec.rb",
        "spec/support/helpers.rb",
        "test/calc_test.rb",
        "lib/test_calc.rb",
    ] {
        assert!(is(p), "{p} is a test file");
    }
    for p in [
        "src/main/kotlin/Calc.kt",
        "src/latest/Calc.kt",
        "src/Contest.cs",
        "src/Billing/Manifest.cs",
        "lib/calc.rb",
        "app/models/spectrum.rb",
    ] {
        assert!(!is(p), "{p} is production code");
    }
    assert_eq!(
        Language::from_path(Path::new("a.kts")),
        Some(Language::Kotlin)
    );
    assert_eq!(
        Language::from_path(Path::new("a.cs")),
        Some(Language::CSharp)
    );
    assert_eq!(Language::from_path(Path::new("a.rb")), Some(Language::Ruby));
}

// @req(CP-58)
#[test]
fn assertion_families_fold_tautologies() {
    use codeproof::dataflow::assertion::{Family, is_tautological};
    let k = Family::Kotlin;
    assert!(is_tautological(k, "assertEquals(x, x)"));
    assert!(is_tautological(k, "assertEquals(expected = x, actual = x)"));
    assert!(is_tautological(k, "y shouldBe y"));
    assert!(is_tautological(k, "y.shouldBe(y)"));
    assert!(is_tautological(k, "assertTrue(true)"));
    assert!(!is_tautological(k, "assertEquals(2, add(1, 1))"));
    assert!(!is_tautological(k, "y shouldBe z"));
    let c = Family::CSharp;
    assert!(is_tautological(c, "Assert.Equal(x, x)"));
    assert!(is_tautological(c, "Assert.AreEqual<int>(x, x)"));
    assert!(is_tautological(c, "Assert.That(true)"));
    assert!(is_tautological(c, "Assert.That(x, Is.EqualTo(x))"));
    assert!(is_tautological(c, "x.Should().Be(x)"));
    assert!(is_tautological(c, "x.ShouldBe(x)"));
    assert!(is_tautological(c, "Assert.IsTrue(1 == 1)"));
    assert!(!is_tautological(c, "Assert.Equal(2, Calc.Add(1, 1))"));
    assert!(!is_tautological(c, "Assert.That(ok)"));
    let r = Family::Ruby;
    assert!(is_tautological(r, "assert true"));
    assert!(is_tautological(r, "assert_equal x, x"));
    assert!(is_tautological(r, "assert_equal(x, x)"));
    assert!(is_tautological(r, "expect(x).to eq(x)"));
    assert!(is_tautological(r, "expect(x).to eq x"));
    assert!(is_tautological(r, "expect(true).to be(true)"));
    assert!(
        is_tautological(r, "expect(1).to be_truthy"),
        "0 and 1 are truthy in Ruby"
    );
    assert!(is_tautological(r, "refute nil"));
    assert!(!is_tautological(r, "assert 0 == x"));
    assert!(!is_tautological(r, "expect(x).to eq(2)"));
    assert!(!is_tautological(r, "expect(x).not_to eq(x)"));
    assert!(is_tautological(r, "expect(1).not_to eq(2)"));
}

// @req(CP-58)
#[test]
fn mutation_operators_cover_new_languages() {
    use codeproof::analyzer::ScannedFile;
    use codeproof::language::Language;
    let generate_mutants = |language: Language, file: &str, src: &str, max: usize| {
        let f = ScannedFile {
            abs_path: file.into(),
            rel_path: file.to_string(),
            language,
            source: src.to_string(),
        };
        codeproof::mutation::operators::generate_mutants(&[f], None, max, None).selected
    };
    let cases = [
        (
            Language::Kotlin,
            "src/main/kotlin/A.kt",
            "fun f(a: Int, b: Int): Boolean { return a >= b && !flag || true }\n",
        ),
        (
            Language::CSharp,
            "src/A.cs",
            "class A { bool F(int a, int b) { return a >= b && !flag || true; } }\n",
        ),
        (
            Language::Ruby,
            "lib/a.rb",
            "def f(a, b)\n  a >= b && !flag || true\nend\n",
        ),
    ];
    for (lang, file, src) in cases {
        let ops: Vec<String> = generate_mutants(lang, file, src, 100)
            .into_iter()
            .map(|m| m.operator)
            .collect();
        for want in [
            "boundary_rel_ge_to_gt",
            "logical_and_to_or",
            "logical_or_to_and",
            "unary_not_remove",
            "bool_true_to_false",
        ] {
            assert!(
                ops.iter().any(|o| o == want),
                "{lang:?} lacks {want}: {ops:?}"
            );
        }
    }
    // String concatenation is never turned into subtraction.
    let ops: Vec<String> = generate_mutants(
        Language::Ruby,
        "lib/b.rb",
        "def g(n)\n  \"id-\" + n\nend\n",
        100,
    )
    .into_iter()
    .map(|m| m.operator)
    .collect();
    assert!(!ops.iter().any(|o| o == "arith_add_to_sub"), "{ops:?}");
}

// @req(CP-58)
#[test]
fn framework_packs_credit_vocabularies_and_reject_unknown_languages() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        &[
            (
                "tests/test_calc.py",
                "from pytest_check import check\nfrom calc import add\n\ndef test_add():\n    check.equal(add(1, 1), 2)\n\ndef test_house():\n    audit.expect(add(1, 1))\n",
            ),
            ("codeproof.toml", "[project]\nname = \"p\"\n"),
        ],
    );
    let f = scan(dir.path());
    let t = "tests/test_calc.py";
    assert!(clean(&f, t, "test_add"), "the built-in pytest-check pack");
    assert!(has(&f, "assertionless_test", t, "test_house"));

    fs::write(
        dir.path().join("codeproof.toml"),
        "[project]\nname = \"p\"\n\n[[framework_pack]]\nname = \"house\"\nlanguage = \"python\"\nassertions = [\"audit.expect\"]\n",
    )
    .unwrap();
    let f = scan(dir.path());
    assert!(clean(&f, t, "test_house"), "a project pack");

    fs::write(
        dir.path().join("codeproof.toml"),
        "[project]\nname = \"p\"\n\n[[framework_pack]]\nname = \"bad\"\nlanguage = \"cobol\"\nassertions = [\"x\"]\n",
    )
    .unwrap();
    let out = Command::new(bin())
        .args(["--color", "never", "scan"])
        .arg(dir.path())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("bad") && err.contains("cobol"), "{err}");
}

#[cfg(unix)]
fn verify_json(root: &Path) -> (i32, serde_json::Value) {
    let out = Command::new(bin())
        .args(["--color", "never", "verify"])
        .arg(root)
        .args(["--format", "json", "--no-cache"])
        .output()
        .unwrap();
    let v = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)));
    (out.status.code().unwrap_or(-1), v)
}

#[cfg(unix)]
// @req(CP-58)
#[test]
fn results_files_are_evidence_only_when_written_by_this_run() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let toml = |cmd: &str| {
        format!(
            "[project]\nname = \"e2e\"\ntest_command = {cmd:?}\nresults = [\"build/*.xml\"]\n\n[[requirements]]\nid = \"REQ-1\"\ntitle = \"adds\"\ntests = [\"adds\"]\nfiles = [\"src/main/kotlin/Calc.kt\"]\n"
        )
    };
    write(
        root,
        &[
            (
                "src/main/kotlin/Calc.kt",
                "fun add(a: Int, b: Int): Int = a + b\n",
            ),
            (
                "src/test/kotlin/CalcTest.kt",
                "class CalcTest {\n    @Test fun adds() { assertEquals(2, add(1, 1)) }\n}\n",
            ),
        ],
    );
    let writes = "mkdir -p build && printf '<testsuite><testcase name=\"adds()\" classname=\"CalcTest\"/></testsuite>' > build/TEST-CalcTest.xml";
    fs::write(root.join("codeproof.toml"), toml(writes)).unwrap();
    let (code, v) = verify_json(root);
    assert_eq!(v["test_run"]["observed_tests"]["formats"][0], "junit-xml");
    assert_eq!(v["verdict"], "pass", "exit {code}: {v}");

    // A failing test in this run's file fails the requirement.
    let fails = "mkdir -p build && printf '<testsuite><testcase name=\"adds()\"><failure/></testcase></testsuite>' > build/TEST-CalcTest.xml";
    fs::write(root.join("codeproof.toml"), toml(fails)).unwrap();
    let (_, v) = verify_json(root);
    assert_eq!(v["verdict"], "fail", "{v}");

    // A green file left by an earlier run is refused: inconclusive.
    let stale = "mkdir -p build && printf '<testsuite><testcase name=\"adds()\"/></testsuite>' > build/TEST-CalcTest.xml && touch -t 202001010000 build/TEST-CalcTest.xml";
    fs::write(root.join("codeproof.toml"), toml(stale)).unwrap();
    let (code, v) = verify_json(root);
    assert_eq!(v["verdict"], "inconclusive", "{v}");
    assert_eq!(code, 3);
    let refused = v["test_run"]["refused_results"].to_string();
    assert!(refused.contains("stale"), "{refused}");
}

// @req(CP-58)
#[test]
fn doctor_smoke_tests_every_grammar() {
    let check = codeproof::doctor::grammar_smoke_test();
    assert!(check.ok, "{}", check.detail);
    for name in ["Kotlin", "C#", "Ruby", "Rust", "Java"] {
        assert!(check.detail.contains(name), "{}", check.detail);
    }
    assert!(check.detail.starts_with("10/10"), "{}", check.detail);
}

const FP_KT_TEST: &str = r#"
import org.junit.jupiter.api.Test
import kotlin.test.assertFailsWith

class LintTest {
    @Test
    fun lintExpect() {
        lint().files(source).run().expectClean()
    }

    @Test
    fun stdlibCheck() {
        val n = compute()
        check(n == 3)
    }

    @Test
    fun throwsTyped() {
        assertFailsWith<IllegalStateException> { compute() }
    }

    @Test
    fun control() {
        compute()
    }
}
"#;

const FP_CS_TEST: &str = r#"
using Shouldly;
using Xunit;

public class ThrowTests
{
    [Fact]
    public void ShouldlyThrow()
    {
        Should.Throw<InvalidOperationException>(() => Run());
    }

    [Fact]
    public void Control()
    {
        Run();
    }
}
"#;

const FP_RB_SPEC: &str = r##"
RSpec.describe Client do
  def self.it_returns(*args, &block)
    it(*args, &block)
  end

  describe "hooks" do
    before do
      expect(Client.ready?).to eq(true)
    end

    it "is ready" do
      Client.start
    end
  end
end

SimpleCov.start do
  skip { |src| src.filename =~ /vendor/ }
end
"##;

const FP_RB_LIB: &str = r##"
class Dispatcher
  def call(kind)
    raise NotImplementedError, "#{kind} is not implemented by #{self.class}"
  end
end
"##;

/// Findings that the pinned corpus repos once raised wrongly (CP-58):
/// Android Lint `expect*`, Kotlin `check()` and `assertFailsWith<E> {}`,
/// Shouldly `Should.Throw`, an RSpec `it(*args)` wrapper, a SimpleCov
/// `skip {}` filter, an expectation in a `before` hook, and an abstract
/// dispatch message built with `#{}`.
// @req(CP-58)
#[test]
fn corpus_false_positives_stay_fixed() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        &[
            ("src/test/kotlin/LintTest.kt", FP_KT_TEST),
            ("tests/Lib.Tests/ThrowTests.cs", FP_CS_TEST),
            ("spec/client_spec.rb", FP_RB_SPEC),
            ("lib/dispatcher.rb", FP_RB_LIB),
            (
                "spec/control_spec.rb",
                "RSpec.describe Client do\n  it \"runs\" do\n    Client.start\n  end\nend\n",
            ),
        ],
    );
    let f = scan(dir.path());
    let kt = "src/test/kotlin/LintTest.kt";
    // Positive controls: each file is scanned and the rule still fires.
    assert!(has(&f, "assertionless_test", kt, "control"), "{f:?}");
    assert!(
        has(
            &f,
            "assertionless_test",
            "tests/Lib.Tests/ThrowTests.cs",
            "Control"
        ),
        "{f:?}"
    );
    assert!(
        has(&f, "assertionless_test", "spec/control_spec.rb", "runs"),
        "{f:?}"
    );
    assert!(clean(&f, kt, "lintExpect"), "{f:?}");
    assert!(clean(&f, kt, "stdlibCheck"), "{f:?}");
    assert!(clean(&f, kt, "throwsTyped"), "{f:?}");
    assert!(
        clean(&f, "tests/Lib.Tests/ThrowTests.cs", "ShouldlyThrow"),
        "{f:?}"
    );
    let spec = "spec/client_spec.rb";
    assert!(
        !f.iter().any(|(_, file, _)| file == spec),
        "no spec finding: the wrapper declares nothing, the hook asserts, \
         and skip{{}} is a filter: {f:?}"
    );
    assert!(clean(&f, "lib/dispatcher.rb", "call"), "{f:?}");
}
