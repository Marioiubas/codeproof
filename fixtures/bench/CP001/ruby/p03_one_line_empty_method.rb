# frozen_string_literal: true

module Billing
  class StripeCharger
    def initialize(client: Stripe::PaymentIntent)
      @client = client
    end

    def charge(customer_id, amount_cents)
      @client.create(customer: customer_id, amount: amount_cents, currency: "usd", confirm: true)
    end

    def refund(payment_intent_id, amount_cents = nil); end
  end
end
