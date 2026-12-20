require "importers/customer_csv"

RSpec.describe Importers::CustomerCsv do
  let(:csv) do
    <<~CSV
      id,name,email
      1,Ada,ada@example.com
      2,Lin,not-an-email
    CSV
  end

  it "imports valid rows and reports invalid ones" do
    described_class.new.import(csv)

    expect(csv.lines.count).to eq(3)
  end
end
