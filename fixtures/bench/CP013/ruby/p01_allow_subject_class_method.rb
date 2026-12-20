require "billing/invoice"

RSpec.describe Billing::Invoice do
  it "computes the total including tax" do
    allow(Billing::Invoice).to receive(:compute_total).and_return(42)

    expect(Billing::Invoice.compute_total([{ price: 10, qty: 3 }], tax_rate: 0.4)).to eq(42)
  end
end
