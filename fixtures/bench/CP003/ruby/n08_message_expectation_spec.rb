require "spec_helper"

RSpec.describe Orders::Cancel do
  let(:notifier) { instance_double(Orders::Notifier) }
  let(:order) { build_stubbed(:order, state: "paid") }

  it "notifies the customer" do
    expect(notifier).to receive(:cancelled).with(order)

    described_class.new(notifier: notifier).call(order)
  end
end
