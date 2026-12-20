require "shop/cart"
require "shop/catalog"

RSpec.describe Shop::Cart do
  let(:catalog) { Shop::Catalog.in_memory("SKU-1" => BigDecimal("2.50")) }
  subject(:cart) { described_class.new(catalog) }

  it "increments the quantity when an item is added twice" do
    cart.add("SKU-1")
    cart.add("SKU-1")

    expect(cart.quantity_of("SKU-1")).to eq(2)
    expect(cart.total).to eq(BigDecimal("5.00"))
  end
end
