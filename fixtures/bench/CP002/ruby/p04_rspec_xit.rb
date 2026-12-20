require "spec_helper"

RSpec.describe Billing::ProrationCalculator do
  subject(:calc) { described_class.new(period_days: 30) }

  it "charges the full price for a full period" do
    expect(calc.amount(price_cents: 3_000, used_days: 30)).to eq(3_000)
  end

  xit "rounds partial periods up to the nearest cent" do
    expect(calc.amount(price_cents: 1_000, used_days: 7)).to eq(234)
  end
end
