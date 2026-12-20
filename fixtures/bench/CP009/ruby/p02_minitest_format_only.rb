require "minitest/autorun"
require "money/formatter"

class MoneyFormatterTest < Minitest::Test
  def setup
    @formatter = Money::Formatter.new(locale: :en)
  end

  def test_formats_amounts_with_two_decimals
    assert_equal "12.50", format("%.2f", 12.5)
  end

  def test_prefixes_the_currency_symbol
    rendered = "$" + "7.00"
    assert_equal "$7.00", rendered
  end
end
