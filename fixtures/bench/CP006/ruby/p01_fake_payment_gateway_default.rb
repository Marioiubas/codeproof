# frozen_string_literal: true

class FakePaymentGateway
  Result = Struct.new(:success?, :reference, keyword_init: true)

  def charge(amount_cents:, token:)
    Result.new(success?: true, reference: "fake_#{SecureRandom.hex(6)}")
  end
end

module PaymentGateway
  def self.default
    @default ||= FakePaymentGateway.new
  end
end
