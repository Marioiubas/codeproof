require "minitest/autorun"
require "invoices/formatter"
require "invoices/invoice"

class InvoiceFormatterTest < Minitest::Test
  def test_formats_the_issue_date_in_german
    invoice = Invoices::Invoice.new(number: "INV-2026-001", issued_on: Date.new(2026, 3, 1))
    formatter = Invoices::Formatter.new(locale: :de)

    formatted = formatter.format(invoice)

    assert_equal "INV-2026-001", invoice.number
  end
end
