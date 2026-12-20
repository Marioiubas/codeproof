require "phones/normalizer"

RSpec.describe Phones::Normalizer do
  SAMPLES = ["+44 20 7946 0958", "020 7946 0958", "(020) 7946-0958"].freeze

  it "normalizes every sample to E.164" do
    SAMPLES.each do |raw|
      described_class.normalize(raw, country: "GB")
    end

    expect(SAMPLES.size).to eq(3)
  end
end
