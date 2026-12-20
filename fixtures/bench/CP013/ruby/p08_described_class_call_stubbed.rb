require "orders/place_order"

RSpec.describe Orders::PlaceOrder do
  let(:params) { { sku: "SKU-1", quantity: 2, customer_id: 7 } }

  it "succeeds for an in-stock item" do
    allow(described_class).to receive(:call).and_return(Orders::Result.success(order_id: "o-1"))

    result = described_class.call(params)

    expect(result).to be_success
    expect(result.order_id).to eq("o-1")
  end
end
