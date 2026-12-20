require_relative '../lib/billing/proration'
require_relative '../lib/billing/plan'

RSpec.describe Billing::Proration do
  # @req(SUB-03)
  it 'credits the unused days of the period' do
    expect(described_class.credit_cents(3000, 10, 30)).to eq(2000)
  end

  # @req(SUB-03)
  it 'recognises monthly plans by code' do
    expect(Billing::Plan.new('pro_monthly', 3000).monthly?).to be(true)
  end
end
