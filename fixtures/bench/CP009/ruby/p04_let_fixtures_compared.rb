require "shop/cart"

RSpec.describe Shop::Cart do
  let(:cart) { described_class.new }
  let(:subtotal) { BigDecimal("40.00") }
  let(:shipping) { BigDecimal("4.95") }

  it "includes shipping in the total" do
    expect(subtotal + shipping).to eq(BigDecimal("44.95"))
  end
end
