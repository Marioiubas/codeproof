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
