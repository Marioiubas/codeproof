require "reports/sales_report"

RSpec.describe Reports::SalesReport do
  subject(:report) { described_class.new(region: :all) }

  it "renders rows with a total line" do
    allow(report).to receive(:load_rows).and_return([
      { region: "North", amount: 120.5 },
      { region: "South", amount: 79.5 }
    ])

    expect(report.render).to eq("North  120.50\nSouth   79.50\nTotal  200.00\n")
  end
end
