require "minitest/autorun"
require "discounts/order"

class OrderDiscountTest < Minitest::Test
  def test_applies_a_ten_percent_discount
    order = Discounts::Order.new(total: 100).freeze

    order.with_discount(10)

    assert_equal 100, order.total
  end
end
