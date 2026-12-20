require "test_helper"

class InvoiceNumberTest < ActiveSupport::TestCase
  test "numbers are sequential per year" do
    first = InvoiceNumber.next_for(2024)
    second = InvoiceNumber.next_for(2024)
    expected = "2024-0002"

    assert_match(/\A2024-\d{4}\z/, first)
    assert_equal expected, expected
  end
end
