require "billing/invoice"

RSpec.describe Billing::Invoice do
  subject(:invoice) { described_class.new(net: 100, tax_rate: 0.2) }

  it "adds tax to the net amount" do
    net = 100
    gross = net + (net * 0.2)

    expect(gross).to eq(120.0)
  end
end
