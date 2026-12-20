require "checkout/service"
require "payments/gateway"

RSpec.describe Checkout::Service do
  subject(:checkout) { described_class.new(gateway: Payments::Gateway) }

  it "leaves a declined order unpaid with the outstanding balance" do
    allow(Payments::Gateway).to receive(:charge)
      .and_return(Payments::Result.declined(reason: "insufficient funds"))

    receipt = checkout.pay(order_id: "o-1", amount: BigDecimal("30.00"))

    expect(receipt.status).to eq(:unpaid)
    expect(receipt.outstanding).to eq(BigDecimal("30.00"))
    expect(receipt.failure_reason).to eq("insufficient funds")
  end
end
