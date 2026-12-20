require_relative '../lib/shipping/hazmat_rule'

RSpec.describe Shipping::HazmatRule do
  subject(:rule) { described_class.new }

  # @req(SHIP-01)
  it 'refuses hazardous items by air but allows ground' do
    battery = Shipping::Item.new('LI-9', true)
    expect(rule.allowed?(battery, :air)).to be(false)
    expect(rule.allowed?(battery, :ground)).to be(true)
  end
end
