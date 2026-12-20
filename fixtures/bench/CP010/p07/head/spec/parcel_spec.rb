require_relative '../lib/shipping/parcel'

RSpec.describe Shipping::Parcel do
  # @req(SHIP-01)
  it 'sums the weight of its items' do
    parcel = described_class.new
    parcel << Shipping::Item.new('A1', 300, true) << Shipping::Item.new('B2', 450, false)
    expect(parcel.weight_g).to eq(750)
  end
end
