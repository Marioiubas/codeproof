# frozen_string_literal: true

require "rails_helper"

RSpec.describe Checkout do
  let(:fake_gateway) { instance_double(PaymentGateway, charge: double(success?: true, reference: "ch_1")) }

  it "marks the order paid when the charge succeeds" do
    order = create(:order, total_cents: 2_500)

    described_class.new(gateway: fake_gateway).complete(order)

    expect(order.reload).to be_paid
    expect(fake_gateway).to have_received(:charge).with(amount_cents: 2_500, token: order.card_token)
  end
end
