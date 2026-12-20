require "spec_helper"

RSpec.describe Shipping::RateCard do
  subject(:card) { described_class.new(zones: { "EU" => 9_00, "US" => 14_00 }) }

  context "with a known zone" do
    it "returns the zone rate" do
      expect(card.rate_for("EU")).to eq(9_00)
    end
  end

  fcontext "with an unknown zone" do
    it "falls back to the highest rate" do
      expect(card.rate_for("APAC")).to eq(14_00)
    end

    it "logs the miss" do
      expect { card.rate_for("APAC") }.to output(/unknown zone APAC/).to_stderr
    end
  end
end
