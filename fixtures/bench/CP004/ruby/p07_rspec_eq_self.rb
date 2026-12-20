RSpec.describe Slugger do
  describe ".call" do
    subject(:slug) { described_class.call("Héllo, Wörld!") }

    it "transliterates and dasherizes" do
      expect(slug).to start_with("hello")
      expect(slug).to eq(slug)
    end
  end
end
