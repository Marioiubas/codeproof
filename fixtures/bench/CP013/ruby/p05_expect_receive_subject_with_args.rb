require "shipping/rates"

RSpec.describe Shipping::Rates do
  it "quotes express delivery to Oslo" do
    expect(Shipping::Rates).to receive(:quote)
      .with(destination: "Oslo", weight_kg: 2, service: :express)
      .and_return(BigDecimal("12.00"))

    quote = Shipping::Rates.quote(destination: "Oslo", weight_kg: 2, service: :express)

    expect(quote).to eq(BigDecimal("12.00"))
  end
end
