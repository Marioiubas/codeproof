require "spec_helper"
require "geo/distance"

RSpec.describe Geo::Distance do
  describe ".haversine" do
    let(:berlin) { [52.5200, 13.4050] }
    let(:paris)  { [48.8566, 2.3522] }

    it "computes the great-circle distance in km" do
      km = described_class.haversine(berlin, paris)
      puts "Berlin -> Paris: #{km.round(1)} km"
    end
  end
end
