require "rack/test"
require "shop/api"
require "shop/order"

RSpec.describe Shop::API do
  include Rack::Test::Methods

  def app
    Shop::API
  end

  it "creates an order from the posted form" do
    post "/orders", sku: "SKU-1", quantity: "2"

    expect(last_response.status).to eq(201)
    expect(Shop::Order.count).to eq(1)
    expect(Shop::Order.last.quantity).to eq(2)
  end
end
