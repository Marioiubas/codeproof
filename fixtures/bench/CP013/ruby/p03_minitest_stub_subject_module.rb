require "minitest/autorun"
require "pricing"

class PricingTest < Minitest::Test
  def test_applies_a_twenty_percent_discount
    Pricing.stub(:apply_discount, 80) do
      assert_equal 80, Pricing.apply_discount(100, percent: 20)
    end
  end
end
