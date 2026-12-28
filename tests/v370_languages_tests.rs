//! v0.37.0: the data-flow rules CP009 (disconnected assertion), CP012
//! (ignored production return) and CP013 (critical behaviour hidden
//! behind mocks) for Kotlin, C# and Ruby, with production names resolved
//! across files by the symbol index (CP-65).
//!
//! Each case is a small repository scanned by the binary: the finding a
//! test must get, and the near miss beside it that must stay clean.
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

/// `(kind, file, symbol)` of every finding of a scan of `files`.
fn scan(files: &[(&str, &str)]) -> Vec<(String, String, String)> {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), files);
    let out = Command::new(bin())
        .args(["--color", "never", "scan"])
        .arg(dir.path())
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

/// The symbols `kind` was reported for in `file`.
fn reported(found: &[(String, String, String)], kind: &str, file: &str) -> Vec<String> {
    let mut out: Vec<String> = found
        .iter()
        .filter(|(k, f, _)| k == kind && f == file)
        .map(|(_, _, s)| s.clone())
        .collect();
    out.sort();
    out
}

const DISCONNECTED: &str = "disconnected_assertion";
const IGNORED: &str = "ignored_production_return";
const MOCKED: &str = "critical_behavior_hidden_behind_mocks";

// ---------------------------------------------------------------- Kotlin

const KT_INVOICE: &str = r#"package shop.billing

class Invoice(private val prices: PriceService? = null) {
    fun total(): Int = 42
    fun charge(sku: String): Int = prices!!.price(sku) * 2
    fun recalculate() {
        println("recalculated")
    }
}

interface PriceService {
    fun price(sku: String): Int
}
"#;

// @req(CP-65)
#[test]
fn kotlin_cp009_flags_a_literal_only_assertion_not_a_production_value() {
    let test = r#"package shop.billing

import org.junit.jupiter.api.Test
import org.junit.jupiter.api.Assertions.assertEquals

class InvoiceTest {
    @Test fun disconnected() {
        val expected = 42
        assertEquals(42, expected)
    }

    @Test fun connected() {
        val expected = 42
        assertEquals(expected, Invoice().total())
    }

    @Test fun throughAHelper() {
        assertTotal("42")
    }

    @Test fun setInACatch() {
        var thrown = false
        try {
            Invoice().charge("x")
        } catch (e: NullPointerException) {
            thrown = true
        }
        assertEquals(true, thrown)
    }

    private fun assertTotal(text: String) {
        assertEquals(text, Invoice().total().toString())
    }
}
"#;
    let found = scan(&[
        ("src/main/kotlin/shop/billing/Invoice.kt", KT_INVOICE),
        ("src/test/kotlin/shop/billing/InvoiceTest.kt", test),
    ]);
    let file = "src/test/kotlin/shop/billing/InvoiceTest.kt";
    assert_eq!(
        reported(&found, DISCONNECTED, file),
        ["disconnected"],
        "{found:?}"
    );
}

// @req(CP-65)
#[test]
fn kotlin_cp012_flags_a_discarded_result_not_a_unit_call_or_an_asserted_one() {
    let test = r#"package shop.billing

import org.junit.jupiter.api.Test
import org.junit.jupiter.api.Assertions.assertEquals

class InvoiceTest {
    @Test fun discarded() {
        val invoice = Invoice()
        invoice.total()
    }

    @Test fun unitCall() {
        val invoice = Invoice()
        invoice.recalculate()
    }

    @Test fun asserted() {
        val invoice = Invoice()
        invoice.total()
        assertEquals(42, invoice.total())
    }
}
"#;
    let found = scan(&[
        ("src/main/kotlin/shop/billing/Invoice.kt", KT_INVOICE),
        ("src/test/kotlin/shop/billing/InvoiceTest.kt", test),
    ]);
    let file = "src/test/kotlin/shop/billing/InvoiceTest.kt";
    assert_eq!(
        reported(&found, IGNORED, file),
        ["invoice.total"],
        "{found:?}"
    );
}

// @req(CP-65)
#[test]
fn kotlin_cp013_flags_only_mocked_values_not_a_real_collaborator() {
    let test = r#"package shop.billing

import io.mockk.every
import io.mockk.mockk
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.Assertions.assertEquals

class InvoiceTest {
    private val prices = mockk<PriceService>()

    @Test fun onlyTheMock() {
        every { prices.price("a") } returns 21
        assertEquals(21, prices.price("a"))
    }

    @Test fun throughTheInvoice() {
        every { prices.price("a") } returns 21
        assertEquals(21, prices.price("a"))
        assertEquals(42, Invoice(prices).charge("a"))
    }

    @Test fun unstubbedMock() {
        assertEquals(0, prices.price("a"))
    }
}
"#;
    let found = scan(&[
        ("src/main/kotlin/shop/billing/Invoice.kt", KT_INVOICE),
        ("src/test/kotlin/shop/billing/InvoiceTest.kt", test),
    ]);
    let file = "src/test/kotlin/shop/billing/InvoiceTest.kt";
    assert_eq!(reported(&found, MOCKED, file), ["onlyTheMock"], "{found:?}");
}

// @req(CP-65)
#[test]
fn kotlin_index_resolves_an_imported_class_from_another_package() {
    let test = r#"package shop.checkout

import org.junit.jupiter.api.Test
import shop.billing.Invoice
import com.acme.external.Ledger

class CheckoutTest {
    @Test fun imported() {
        Invoice().total()
    }

    @Test fun external() {
        Ledger().total()
    }
}
"#;
    let found = scan(&[
        ("src/main/kotlin/shop/billing/Invoice.kt", KT_INVOICE),
        ("src/test/kotlin/shop/checkout/CheckoutTest.kt", test),
    ]);
    let file = "src/test/kotlin/shop/checkout/CheckoutTest.kt";
    // `Ledger` is not the repository's: the index abstains.
    assert_eq!(
        reported(&found, IGNORED, file),
        ["Invoice().total"],
        "{found:?}"
    );
}

// ---------------------------------------------------------------- C#

const CS_INVOICE: &str = r#"namespace Shop.Billing
{
    public interface IPriceService
    {
        int Price(string sku);
    }

    public class Invoice
    {
        private readonly IPriceService _prices;
        public Invoice() { }
        public Invoice(IPriceService prices) { _prices = prices; }
        public int Total() { return 42; }
        public int Charge(string sku) { return _prices.Price(sku) * 2; }
        public void Recalculate() { }
    }
}
"#;

// @req(CP-65)
#[test]
fn csharp_cp009_flags_a_literal_only_assertion_not_a_production_value() {
    let test = r#"using Xunit;
using Shop.Billing;

namespace Shop.Billing.Tests
{
    public class InvoiceTests
    {
        [Fact]
        public void Disconnected()
        {
            var expected = 42;
            Assert.Equal(42, expected);
        }

        [Fact]
        public void Connected()
        {
            var expected = 42;
            Assert.Equal(expected, new Invoice().Total());
        }

        [Fact]
        public void SetInACatch()
        {
            var thrown = false;
            try { new Invoice().Charge("x"); }
            catch (System.NullReferenceException) { thrown = true; }
            Assert.True(thrown);
        }

        [Fact]
        public void Captured()
        {
            var total = 0;
            var ex = Record.Exception(() => { total = new Invoice().Total(); });
            Assert.Equal(42, total);
        }
    }
}
"#;
    let found = scan(&[
        ("src/Shop/Billing/Invoice.cs", CS_INVOICE),
        ("tests/Shop.Tests/InvoiceTests.cs", test),
    ]);
    let file = "tests/Shop.Tests/InvoiceTests.cs";
    assert_eq!(
        reported(&found, DISCONNECTED, file),
        ["Disconnected"],
        "{found:?}"
    );
}

// @req(CP-65)
#[test]
fn csharp_cp012_flags_a_discarded_result_not_a_void_call_or_an_asserted_one() {
    let test = r#"using Xunit;
using Shop.Billing;

namespace Shop.Billing.Tests
{
    public class InvoiceTests
    {
        [Fact]
        public void Discarded()
        {
            var invoice = new Invoice();
            invoice.Total();
        }

        [Fact]
        public void VoidCall()
        {
            var invoice = new Invoice();
            invoice.Recalculate();
        }

        [Fact]
        public void Asserted()
        {
            var invoice = new Invoice();
            invoice.Total();
            Assert.Equal(42, invoice.Total());
        }

        [Fact]
        [ExpectedException(typeof(System.NullReferenceException))]
        public void ExpectedToThrow()
        {
            new Invoice().Charge("x");
        }
    }
}
"#;
    let found = scan(&[
        ("src/Shop/Billing/Invoice.cs", CS_INVOICE),
        ("tests/Shop.Tests/InvoiceTests.cs", test),
    ]);
    let file = "tests/Shop.Tests/InvoiceTests.cs";
    assert_eq!(
        reported(&found, IGNORED, file),
        ["invoice.Total"],
        "{found:?}"
    );
}

// @req(CP-65)
#[test]
fn csharp_cp013_flags_only_mocked_values_not_a_real_collaborator() {
    let test = r#"using Moq;
using NSubstitute;
using Xunit;
using Shop.Billing;

namespace Shop.Billing.Tests
{
    public class InvoiceTests
    {
        private readonly Mock<IPriceService> _prices = new Mock<IPriceService>();

        [Fact]
        public void OnlyTheMock()
        {
            _prices.Setup(p => p.Price("a")).Returns(21);
            Assert.Equal(21, _prices.Object.Price("a"));
        }

        [Fact]
        public void OnlyTheSubstitute()
        {
            var prices = Substitute.For<IPriceService>();
            prices.Price("a").Returns(21);
            Assert.Equal(21, prices.Price("a"));
        }

        [Fact]
        public void ThroughTheInvoice()
        {
            _prices.Setup(p => p.Price("a")).Returns(21);
            Assert.Equal(21, _prices.Object.Price("a"));
            Assert.Equal(42, new Invoice(_prices.Object).Charge("a"));
        }
    }
}
"#;
    let found = scan(&[
        ("src/Shop/Billing/Invoice.cs", CS_INVOICE),
        ("tests/Shop.Tests/InvoiceTests.cs", test),
    ]);
    let file = "tests/Shop.Tests/InvoiceTests.cs";
    assert_eq!(
        reported(&found, MOCKED, file),
        ["OnlyTheMock", "OnlyTheSubstitute"],
        "{found:?}"
    );
}

// @req(CP-65)
#[test]
fn csharp_index_resolves_a_class_through_a_using_directive() {
    let test = r#"using Xunit;
using Shop.Billing;
using Acme.External;

namespace Shop.Checkout.Tests
{
    public class CheckoutTests
    {
        [Fact]
        public void Imported()
        {
            var invoice = new Invoice();
            invoice.Total();
        }

        [Fact]
        public void External()
        {
            var ledger = new Ledger();
            ledger.Total();
        }
    }
}
"#;
    let found = scan(&[
        ("src/Shop/Billing/Invoice.cs", CS_INVOICE),
        ("tests/Shop.Checkout.Tests/CheckoutTests.cs", test),
    ]);
    let file = "tests/Shop.Checkout.Tests/CheckoutTests.cs";
    // `Ledger` is not the repository's: the index abstains.
    assert_eq!(
        reported(&found, IGNORED, file),
        ["invoice.Total"],
        "{found:?}"
    );
}

// ---------------------------------------------------------------- Ruby

const RB_INVOICE: &str = r#"module Billing
  class Invoice
    def initialize(prices = nil)
      @prices = prices
    end

    def calculate_total
      42
    end

    def charge(sku)
      @prices.price(sku) * 2
    end

    def submit
      true
    end
  end
end
"#;

// @req(CP-65)
#[test]
fn ruby_cp009_flags_a_literal_only_assertion_not_a_production_value() {
    let test = r#"require "billing/invoice"

RSpec.describe Billing::Invoice do
  it "disconnected" do
    expected = 42
    expect(expected).to eq(42)
  end

  it "connected" do
    expected = 42
    expect(described_class.new.calculate_total).to eq(expected)
  end

  it "set in a block" do
    seen = false
    [1].each { seen = true }
    expect(seen).to eq(true)
  end

  it "through a project helper" do
    assert_total 42
  end
end
"#;
    let found = scan(&[
        ("lib/billing/invoice.rb", RB_INVOICE),
        ("spec/billing/invoice_spec.rb", test),
    ]);
    let file = "spec/billing/invoice_spec.rb";
    assert_eq!(
        reported(&found, DISCONNECTED, file),
        ["disconnected"],
        "{found:?}"
    );
}

// @req(CP-65)
#[test]
fn ruby_cp012_flags_a_discarded_query_not_a_command_or_an_asserted_one() {
    let test = r#"require "billing/invoice"

RSpec.describe Billing::Invoice do
  it "discarded" do
    invoice = Billing::Invoice.new
    invoice.calculate_total
  end

  it "a command" do
    invoice = Billing::Invoice.new
    invoice.submit
  end

  it "asserted" do
    invoice = Billing::Invoice.new
    invoice.calculate_total
    expect(invoice.calculate_total).to eq(42)
  end
end
"#;
    let found = scan(&[
        ("lib/billing/invoice.rb", RB_INVOICE),
        ("spec/billing/invoice_spec.rb", test),
    ]);
    let file = "spec/billing/invoice_spec.rb";
    assert_eq!(
        reported(&found, IGNORED, file),
        ["invoice.calculate_total"],
        "{found:?}"
    );
}

// @req(CP-65)
#[test]
fn ruby_cp013_flags_only_stubbed_values_not_a_real_collaborator() {
    let test = r#"require "billing/invoice"

RSpec.describe Billing::Invoice do
  let(:prices) { instance_double("PriceService", price: 21) }

  it "only the double" do
    expect(prices.price("a")).to eq(21)
  end

  it "stubs the object under test" do
    invoice = described_class.new
    allow(invoice).to receive(:calculate_total).and_return(7)
    expect(invoice.calculate_total).to eq(7)
  end

  it "through the invoice" do
    expect(prices.price("a")).to eq(21)
    expect(described_class.new(prices).charge("a")).to eq(42)
  end
end
"#;
    let found = scan(&[
        ("lib/billing/invoice.rb", RB_INVOICE),
        ("spec/billing/invoice_spec.rb", test),
    ]);
    let file = "spec/billing/invoice_spec.rb";
    assert_eq!(
        reported(&found, MOCKED, file),
        ["only the double", "stubs the object under test"],
        "{found:?}"
    );
}

// @req(CP-65)
#[test]
fn ruby_index_resolves_a_constant_defined_in_another_file() {
    // Minitest, no `describe`, no naming convention: only the index knows
    // `Billing::Invoice` is the repository's.
    let test = r#"require "minitest/autorun"

class CheckoutFlowTest < Minitest::Test
  def test_discards
    invoice = Billing::Invoice.new
    invoice.calculate_total
  end

  def test_external
    ledger = Acme::Ledger.new
    ledger.calculate_total
  end
end
"#;
    let found = scan(&[
        ("lib/billing/invoice.rb", RB_INVOICE),
        ("test/checkout_flow_test.rb", test),
    ]);
    let file = "test/checkout_flow_test.rb";
    // `Acme::Ledger` is not the repository's: the index abstains.
    assert_eq!(
        reported(&found, IGNORED, file),
        ["invoice.calculate_total"],
        "{found:?}"
    );
}

// ------------------------------------------- 0.37 review: false positives

const KT_CALC: &str = r#"package acme

data class Point(val x: Int, val y: Int)

class Calc {
    fun compute(): Int = 42
    fun add(a: Int, b: Int) = a + b
    fun save(p: Point): Boolean = p.x > 0
    fun twice(): Int = compute() * 2
}
"#;

const KT_CALC_PATH: &str = "src/main/kotlin/acme/Calc.kt";

/// A Kotlin JUnit test class in package `acme` with `tests` as its body.
fn kt_test_class(imports: &str, tests: &str) -> String {
    format!(
        "package acme\n\nimport org.junit.jupiter.api.Test\nimport org.junit.jupiter.api.Assertions.assertEquals\nimport org.junit.jupiter.api.Assertions.assertTrue\nimport org.junit.jupiter.api.Assertions.assertFalse\n{imports}\nclass CalcTest {{\n{tests}\n    @Test fun genuine() {{\n        val v = 2\n        assertEquals(2, v)\n    }}\n}}\n"
    )
}

// @req(CP-65)
#[test]
fn kotlin_cp009_follows_assignments_in_when_entries_and_braceless_branches() {
    let tests = r#"
    @Test fun whenBlock() {
        var v = 1
        when (Calc().compute()) { 42 -> { v = 2 }; else -> {} }
        assertEquals(2, v)
    }
    @Test fun whenBare() {
        var v = 1
        when (Calc().compute()) { 42 -> v = 2 }
        assertEquals(2, v)
    }
    @Test fun ifBare() {
        var v = 1
        if (Calc().compute() == 42) v = 2
        assertEquals(2, v)
    }
    @Test fun ifElseBare() {
        var v = 1
        if (Calc().compute() == 42) v = 2 else v = 3
        assertEquals(2, v)
    }
    @Test fun loopBody() {
        var found = false
        for (i in 1..50) { if (i == Calc().compute()) found = true }
        assertTrue(found)
    }
    @Test fun whileBare() {
        var n = 0
        while (n < Calc().compute()) n = n + 1
        assertEquals(42, n)
    }
"#;
    let file = "src/test/kotlin/acme/CalcTest.kt";
    let found = scan(&[(KT_CALC_PATH, KT_CALC), (file, &kt_test_class("", tests))]);
    // Control: a literal-only assertion is still flagged.
    assert_eq!(
        reported(&found, DISCONNECTED, file),
        ["genuine"],
        "{found:?}"
    );
}

// @req(CP-65)
#[test]
fn kotlin_cp009_string_templates_are_not_literals() {
    let tests = r#"
    @Test fun shortTemplate() {
        val n = Calc().compute()
        assertEquals("v=42", "v=$n")
    }
    @Test fun rawShortTemplate() {
        val n = Calc().compute()
        assertEquals("v=42", """v=$n""")
    }
    @Test fun rawBlockTemplate() {
        assertEquals("v=42", """v=${Calc().compute()}""")
    }
    @Test fun constantsOnly() {
        assertEquals("v=3", "v=" + """3""")
    }
"#;
    let file = "src/test/kotlin/acme/CalcTest.kt";
    let found = scan(&[(KT_CALC_PATH, KT_CALC), (file, &kt_test_class("", tests))]);
    // Control: strings without templates are still literals.
    assert_eq!(
        reported(&found, DISCONNECTED, file),
        ["constantsOnly", "genuine"],
        "{found:?}"
    );
}

// @req(CP-65)
#[test]
fn kotlin_cp009_matcher_like_names_are_values_outside_matcher_position() {
    // `haversine`, `best`, `beautify`, `containsDigit`: same-package
    // functions the index does not know, named like matchers.
    let test = r#"package geo

import org.junit.jupiter.api.Test
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertTrue

class GeoTest {
    @Test fun distance() {
        assertEquals(5.0, haversine(0.0, 0.0, 3.0, 4.0))
    }
    @Test fun bestOf() {
        assertEquals(3, best(listOf(1, 2, 3)))
    }
    @Test fun pretty() {
        assertEquals("A", beautify("a"))
    }
    @Test fun digits() {
        assertTrue(containsDigit("a1"))
    }
    @Test fun genuine() {
        val x = 3
        assertEquals(3, x)
    }
}
"#;
    let file = "src/test/kotlin/geo/GeoTest.kt";
    let found = scan(&[(file, test)]);
    assert_eq!(
        reported(&found, DISCONNECTED, file),
        ["genuine"],
        "{found:?}"
    );
}

// @req(CP-65)
#[test]
fn kotlin_cp009_follows_writes_through_local_functions_objects_and_expressions() {
    let tests = r#"
    @Test fun localFun() {
        var v = 0
        fun set() { v = Calc().compute() }
        set()
        assertEquals(42, v)
    }
    @Test fun anonymousFun() {
        var v = 0
        val f = fun() { v = Calc().compute() }
        f()
        assertEquals(42, v)
    }
    @Test fun objectExpression() {
        var v = 0
        val r = object : Runnable { override fun run() { v = Calc().compute() } }
        r.run()
        assertEquals(42, v)
    }
    @Test fun runInAnExpression() {
        var hit = false
        Calc().save(Point(1, 2)) || run { hit = true; false }
        assertFalse(hit)
    }
"#;
    let file = "src/test/kotlin/acme/CalcTest.kt";
    let found = scan(&[(KT_CALC_PATH, KT_CALC), (file, &kt_test_class("", tests))]);
    assert_eq!(
        reported(&found, DISCONNECTED, file),
        ["genuine"],
        "{found:?}"
    );
}

// @req(CP-65)
#[test]
fn kotlin_cp013_a_mock_running_its_real_method_is_not_a_stubbed_value() {
    let imports = "import io.mockk.every\nimport io.mockk.mockk\nimport org.mockito.kotlin.mock\nimport org.mockito.kotlin.whenever\nimport org.mockito.Mockito.doCallRealMethod\n";
    let tests = r#"
    @Test fun thenCallRealMethod() {
        val c = mock<Calc>()
        whenever(c.compute()).thenReturn(1)
        whenever(c.twice()).thenCallRealMethod()
        assertEquals(2, c.twice())
    }
    @Test fun callOriginal() {
        val c = mockk<Calc>()
        every { c.compute() } returns 1
        every { c.twice() } answers { callOriginal() }
        assertEquals(2, c.twice())
    }
    @Test fun doCallRealMethod() {
        val c = mock<Calc>()
        whenever(c.compute()).thenReturn(1)
        doCallRealMethod().whenever(c).twice()
        assertEquals(2, c.twice())
    }
    @Test fun onlyTheStub() {
        val c = mockk<Calc>()
        every { c.compute() } returns 1
        assertEquals(1, c.compute())
    }
    @Test fun onlyTheStubbedMemberOfASpy() {
        val c = mock<Calc>()
        whenever(c.compute()).thenReturn(1)
        whenever(c.twice()).thenCallRealMethod()
        assertEquals(1, c.compute())
    }
"#;
    let file = "src/test/kotlin/acme/CalcTest.kt";
    let found = scan(&[
        (KT_CALC_PATH, KT_CALC),
        (file, &kt_test_class(imports, tests)),
    ]);
    // Controls: a test asserting only what it stubbed is still flagged,
    // on a mock and on the stubbed member of one running real code.
    assert_eq!(
        reported(&found, MOCKED, file),
        ["onlyTheStub", "onlyTheStubbedMemberOfASpy"],
        "{found:?}"
    );
}

const CS_CALC: &str = r#"namespace Acme
{
    public class Calc
    {
        public virtual int Compute() => 42;
        public int Twice() => Compute() * 2;
        public (int, int) Pair() => (1, 2);
        public bool Save(int p) => p > 0;
        public System.Threading.Tasks.Task<int> ComputeAsync() => System.Threading.Tasks.Task.FromResult(42);
    }
}
"#;

/// An xUnit test class over `Calc` with `tests` as its body.
fn cs_test_class(tests: &str) -> String {
    format!(
        "using Acme;\nusing Moq;\nusing NSubstitute;\nusing FakeItEasy;\nusing Xunit;\n\nnamespace Acme.Tests\n{{\n    public class CalcTests\n    {{\n        private readonly Calc _sut = new Calc();\n{tests}\n        [Fact]\n        public void Genuine()\n        {{\n            var v = 2;\n            Assert.Equal(2, v);\n        }}\n    }}\n}}\n"
    )
}

// @req(CP-65)
#[test]
fn csharp_cp013_partial_substitutes_and_call_base_mocks_are_spies() {
    let tests = r#"
        [Fact]
        public void PartsOf()
        {
            var s = Substitute.ForPartsOf<Calc>();
            s.Compute().Returns(1);
            Assert.Equal(2, s.Twice());
        }

        [Fact]
        public void CallBaseInitializer()
        {
            var m = new Mock<Calc> { CallBase = true };
            m.Setup(x => x.Compute()).Returns(1);
            Assert.Equal(2, m.Object.Twice());
        }

        [Fact]
        public void CallBaseSetup()
        {
            var m = new Mock<Calc>();
            m.Setup(x => x.Compute()).Returns(1);
            m.Setup(x => x.Twice()).CallBase();
            Assert.Equal(2, m.Object.Twice());
        }

        [Fact]
        public void OnlyTheStub()
        {
            var m = new Mock<Calc>();
            m.Setup(x => x.Compute()).Returns(1);
            Assert.Equal(1, m.Object.Compute());
        }

        [Fact]
        public void OnlyTheStubbedMemberOfASpy()
        {
            var s = Substitute.ForPartsOf<Calc>();
            s.Compute().Returns(1);
            Assert.Equal(1, s.Compute());
        }
"#;
    let file = "tests/CalcTests.cs";
    let found = scan(&[("src/Calc.cs", CS_CALC), (file, &cs_test_class(tests))]);
    // Controls: a full mock's stubbed value, and the stubbed member of a
    // spy, are still flagged.
    assert_eq!(
        reported(&found, MOCKED, file),
        ["OnlyTheStub", "OnlyTheStubbedMemberOfASpy"],
        "{found:?}"
    );
}

// @req(CP-65)
#[test]
fn csharp_cp009_follows_writes_through_local_functions_tuples_and_expressions() {
    let tests = r#"
        [Fact]
        public void LocalFunction()
        {
            var v = 0;
            void Set() { v = _sut.Compute(); }
            Set();
            Assert.Equal(42, v);
        }

        [Fact]
        public void TupleDeconstruction()
        {
            var a = 0; var b = 0;
            (a, b) = _sut.Pair();
            Assert.Equal(1, a);
        }

        [Fact]
        public void AssignmentInAnExpression()
        {
            var hit = false;
            _ = _sut.Save(1) || (hit = true);
            Assert.False(hit);
        }
"#;
    let file = "tests/CalcTests.cs";
    let found = scan(&[("src/Calc.cs", CS_CALC), (file, &cs_test_class(tests))]);
    assert_eq!(
        reported(&found, DISCONNECTED, file),
        ["Genuine"],
        "{found:?}"
    );
}

// @req(CP-65)
#[test]
fn csharp_cp012_names_the_receiver_as_written() {
    let tests = r#"
        [Fact]
        public void Discards()
        {
            new Calc().ComputeAsync();
        }
"#;
    let file = "tests/CalcTests.cs";
    let found = scan(&[("src/Calc.cs", CS_CALC), (file, &cs_test_class(tests))]);
    assert_eq!(
        reported(&found, IGNORED, file),
        ["new Calc().ComputeAsync"],
        "{found:?}"
    );
}

const RB_CALC: &str = r#"module Acme
  class Calc
    def compute
      42
    end

    def add(a, b)
      a + b
    end

    def save(x)
      true
    end
  end

  class Filler
    def fill(list)
      list << 1
    end
  end
end
"#;

/// An RSpec file describing `Acme::Calc` with `examples` as its body.
fn rb_spec(examples: &str) -> String {
    format!(
        "require \"acme/calc\"\n\nRSpec.describe Acme::Calc do\n{examples}\n  it \"genuine\" do\n    x = 2\n    expect(x).to eq(2)\n  end\nend\n"
    )
}

// @req(CP-65)
#[test]
fn ruby_cp009_follows_assignments_in_rescue_clauses() {
    let examples = r#"
  it "begin rescue" do
    raised = false
    begin
      Acme::Calc.new.add(nil, 1)
    rescue NoMethodError
      raised = true
    end
    expect(raised).to be true
  end

  it "do rescue ensure" do
    raised = false
    Acme::Calc.new.add(nil, 1)
  rescue NoMethodError
    raised = true
  ensure
    expect(raised).to be true
  end
"#;
    let file = "spec/acme/calc_spec.rb";
    let found = scan(&[("lib/acme/calc.rb", RB_CALC), (file, &rb_spec(examples))]);
    assert_eq!(
        reported(&found, DISCONNECTED, file),
        ["genuine"],
        "{found:?}"
    );
}

// @req(CP-65)
#[test]
fn ruby_cp009_matcher_arguments_and_receivers_are_values() {
    let examples = r#"
  let(:calc) { described_class.new }

  it "a helper in the matcher" do
    expect(42).to eq(helper.compute)
  end

  it "the subject in the matcher" do
    expect(42).to eq(subject.compute)
  end

  it "a comparison in the matcher" do
    expect(true).to be(helper.compute == 42)
  end

  it "a let in the matcher" do
    expect(42).to eq(calc.compute)
  end

  it "a bare matcher" do
    expect(2).to be_positive
  end

  it "composed matchers" do
    expect(2).to eq(1).or eq(2)
  end
"#;
    let file = "spec/acme/calc_spec.rb";
    let found = scan(&[("lib/acme/calc.rb", RB_CALC), (file, &rb_spec(examples))]);
    // Control: matchers built only from literals are still flagged.
    assert_eq!(
        reported(&found, DISCONNECTED, file),
        ["a bare matcher", "composed matchers", "genuine"],
        "{found:?}"
    );
}

// @req(CP-65)
#[test]
fn ruby_cp009_follows_writes_through_multiple_assignment_and_aliases() {
    let examples = r#"
  it "multiple assignment" do
    a = 0
    a, b = Acme::Calc.new.compute, 1
    expect(a).to eq(42)
  end

  it "an assignment in an expression" do
    called = false
    @calc = Acme::Calc.new
    @calc.save(1) and called = true
    expect(called).to be true
  end

  it "an alias" do
    a = []
    b = a
    Acme::Filler.new.fill(b)
    expect(a).to eq([1])
  end

  it "a container" do
    a = []
    h = { list: a }
    Acme::Filler.new.fill(h[:list])
    expect(a).to eq([1])
  end
"#;
    let file = "spec/acme/calc_spec.rb";
    let found = scan(&[("lib/acme/calc.rb", RB_CALC), (file, &rb_spec(examples))]);
    assert_eq!(
        reported(&found, DISCONNECTED, file),
        ["genuine"],
        "{found:?}"
    );
}

// @req(CP-65)
#[test]
fn ruby_cp013_and_call_original_is_not_a_stub() {
    let examples = r#"
  it "calls the original" do
    calc = Acme::Calc.new
    allow(calc).to receive(:compute).and_call_original
    expect(calc.compute).to eq(42)
  end

  it "wraps the original" do
    calc = Acme::Calc.new
    allow(calc).to receive(:compute).and_wrap_original { |m| m.call + 1 }
    expect(calc.compute).to eq(43)
  end

  it "only the stub" do
    calc = Acme::Calc.new
    allow(calc).to receive(:compute).and_return(7)
    expect(calc.compute).to eq(7)
  end
"#;
    let file = "spec/acme/calc_spec.rb";
    let found = scan(&[("lib/acme/calc.rb", RB_CALC), (file, &rb_spec(examples))]);
    assert_eq!(
        reported(&found, MOCKED, file),
        ["only the stub"],
        "{found:?}"
    );
}

/// Scans `files`, returning how long the scan took.
fn timed_scan(files: &[(&str, &str)]) -> (std::time::Duration, Vec<(String, String, String)>) {
    let start = std::time::Instant::now();
    let found = scan(files);
    (start.elapsed(), found)
}

// @req(CP-65)
#[test]
fn csharp_and_ruby_data_flow_is_linear_in_the_tests_of_a_file() {
    // 0.37.0 re-read every member of the enclosing class for each test:
    // 4,000 tests took 82 s. Growth is measured, not seconds, which say as
    // much about the machine: four times the tests take four times as long
    // when linear, and sixteen times when each reads all the others.
    let grows = |language: &str, scan: &dyn Fn(usize) -> std::time::Duration| {
        // The best of several rounds: one alone also measures what else runs.
        use std::time::Duration;
        let within = |small: Duration, large: Duration| large < small * 8 + Duration::from_secs(2);
        let (mut small, mut large) = (Duration::MAX, Duration::MAX);
        for _ in 0..4 {
            small = small.min(scan(1_000));
            large = large.min(scan(4_000));
            if within(small, large) {
                break;
            }
        }
        assert!(
            within(small, large),
            "{language}: 1,000 tests took {small:?}, 4,000 took {large:?}"
        );
    };
    grows("C#", &|n| {
        let tests: String = (0..n)
            .map(|i| {
                format!(
                    "        [Fact]\n        public void T{i}()\n        {{\n            Assert.Equal(42, _sut.Compute());\n        }}\n"
                )
            })
            .collect();
        let (took, found) = timed_scan(&[
            ("src/Calc.cs", CS_CALC),
            ("tests/CalcTests.cs", &cs_test_class(&tests)),
        ]);
        assert_eq!(
            reported(&found, DISCONNECTED, "tests/CalcTests.cs"),
            ["Genuine"]
        );
        took
    });
    grows("Ruby", &|n| {
        let examples: String = (0..n)
            .map(|i| format!("  it \"t{i}\" do\n    expect(calc.compute).to eq(42)\n  end\n"))
            .collect();
        let spec = rb_spec(&format!(
            "  let(:calc) {{ described_class.new }}\n  before {{ @x = 1 }}\n{examples}"
        ));
        let (took, found) = timed_scan(&[
            ("lib/acme/calc.rb", RB_CALC),
            ("spec/acme/calc_spec.rb", &spec),
        ]);
        assert_eq!(
            reported(&found, DISCONNECTED, "spec/acme/calc_spec.rb"),
            ["genuine"]
        );
        took
    });
}

// @req(CP-65)
#[test]
fn a_file_the_parser_cannot_finish_is_reported_unanalysed() {
    // tree-sitter-kotlin-ng's external scanner never finishes on this
    // malformed file (the U+FFFD), its memory growing without bound.
    let text = "    fun finallyFlag() {\n        var done = false\n        try { Calc().compute() } finally { done = true }\n  \u{fffd}     assertTrue(done)\n        var found = false\n        for (i in 1..50) { if (i == Calc().compute()) { found = true; break } }\n        assertTrue(found)\n    fun andAssign() {\n        var called = false\n        Calc().save(Point(1, 2)).takeIf { it }?.let { called = true }\n        assertTrue(called)\n    }\n    @Test\n    fun elvisReturn() {\n        var hit = false\n        Calc().save(Point(1, 2)) || run { hit = true; false }\n        assertFalse(hit)\n    }";
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), &[("src/test/kotlin/ATest.kt", text)]);
    let mut child = Command::new(bin())
        .args(["--color", "never", "scan"])
        .arg(dir.path())
        .args(["--format", "json", "--no-cache"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let start = std::time::Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        if start.elapsed().as_secs() > 120 {
            child.kill().unwrap();
            panic!("the scan did not finish");
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    let mut out = Vec::new();
    std::io::Read::read_to_end(&mut child.stdout.take().unwrap(), &mut out).unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
    let unanalysed = v["unanalyzed"].as_array().unwrap();
    assert_eq!(unanalysed.len(), 1, "{v}");
    assert_eq!(unanalysed[0]["file"], "src/test/kotlin/ATest.kt", "{v}");
    // Unanalysed files exit 3: never a clean pass.
    assert_eq!(status.code(), Some(3), "{v}");
}

// @req(CP-65)
#[test]
fn gradle_test_fixtures_are_test_support_not_production() {
    let fixture = r#"package acme

class CalcFixture {
    fun sample(): Int = 7
}
"#;
    let test = r#"package acme

import org.junit.jupiter.api.Test

class CalcTest {
    @Test fun discardsAFixture() {
        CalcFixture().sample()
    }

    @Test fun discardsProduction() {
        Calc().compute()
    }
}
"#;
    let file = "src/test/kotlin/acme/CalcTest.kt";
    let found = scan(&[
        (KT_CALC_PATH, KT_CALC),
        ("src/testFixtures/kotlin/acme/CalcFixture.kt", fixture),
        (file, test),
    ]);
    // Control: a discarded production result is still flagged.
    assert_eq!(
        reported(&found, IGNORED, file),
        ["Calc().compute"],
        "{found:?}"
    );
}
