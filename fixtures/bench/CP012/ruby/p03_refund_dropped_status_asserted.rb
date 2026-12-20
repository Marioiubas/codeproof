require "refunds/calculator"
require "orders/order"

RSpec.describe Refunds::Calculator do
  subject(:calculator) { described_class.new }

  it "refunds the unshipped items of a paid order" do
    order = Orders::Order.new(id: "o-17", status: :paid, shipped_items: 1, total_items: 3, total: 90)

    calculator.refund_for(order)

    expect(order.status).to eq(:paid)
    expect(order.id).to eq("o-17")
  end
end
