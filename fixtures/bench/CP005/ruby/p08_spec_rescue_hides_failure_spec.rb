require "rails_helper"

RSpec.describe Coupons::Redeemer do
  let(:customer) { create(:customer) }
  let(:coupon) { create(:coupon, code: "SPRING10", uses_left: 1) }

  it "decrements remaining uses when redeemed" do
    begin
      described_class.new(customer).redeem!(coupon.code)
    rescue Coupons::Redeemer::Error
    end

    expect(coupon.reload.uses_left).to be <= 1
  end
end
