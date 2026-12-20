require "spec_helper"

RSpec.describe Billing::StripeSync do
  xit "reconciles refunds created outside the app" do
    described_class.new(account: create(:account)).sync_refunds!
  end
end
