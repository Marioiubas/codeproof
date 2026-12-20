RSpec.describe Money do
  it "treats different currencies as different values" do
    expect(Money.new(100, "EUR")).not_to eq(Money.new(100, "USD"))
    expect(Money.new(100, "EUR")).to eq(Money.from_cents(10_000, "EUR"))
  end
end
