require "spec_helper"

RSpec.describe Layout::Box do
  let(:box) { described_class.new(width: 400, height: 300) }

  describe "#fit" do
    it "scales a larger image down preserving aspect ratio" do
      expect(box.fit(800, 400)).to eq([400, 200])
    end

    it "leaves a smaller image untouched" do
      expect(box.fit(100, 50)).to eq([100, 50])
    end
  end

  context "when fit is called with zero width" do
    it "raises" do
      expect { box.fit(0, 10) }.to raise_error(ArgumentError, /width/)
    end
  end
end
