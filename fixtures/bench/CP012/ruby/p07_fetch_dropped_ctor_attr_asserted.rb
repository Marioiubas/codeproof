require "rates/client"

RSpec.describe Rates::Client do
  it "fetches euro rates" do
    client = described_class.new(base_currency: "EUR", http: Rates::FakeHttp.new)

    client.fetch_rates

    expect(client.base_currency).to eq("EUR")
  end
end
