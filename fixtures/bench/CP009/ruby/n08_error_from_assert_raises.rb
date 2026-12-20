require "minitest/autorun"
require "money/money"

class MoneyTest < Minitest::Test
  def test_rejects_negative_amounts
    error = assert_raises(ArgumentError) { Money::Money.new(-1, "EUR") }

    assert_equal "amount must not be negative: -1", error.message
  end
end
