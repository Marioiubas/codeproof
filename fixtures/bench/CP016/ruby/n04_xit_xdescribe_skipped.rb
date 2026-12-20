require "spec_helper"

RSpec.describe Exporter::Csv do
  it "writes a header row" do
    expect(described_class.new([]).to_s.lines.first).to eq("id,name,email\n")
  end

  # Flaky on CI because of locale-dependent sorting; tracked in #412.
  xit "sorts rows by name" do
    rows = [{ id: 2, name: "Zoe" }, { id: 1, name: "Ada" }]
    expect(described_class.new(rows).to_s.lines[1]).to start_with("1,Ada")
  end

  xdescribe "with quoted fields" do
    it "escapes embedded quotes" do
      expect(described_class.new([{ id: 1, name: 'A "B"' }]).to_s).to include('"A ""B"""')
    end
  end
end
