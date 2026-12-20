module Payments
  class RefundService
    def initialize(gateway, logger: Rails.logger)
      @gateway = gateway
      @logger = logger
    end

    def refund(charge_id, amount_cents)
      @gateway.refund(charge_id, amount: amount_cents)
    rescue Gateway::Error => e
      @logger.error("refund failed charge=#{charge_id} amount=#{amount_cents}: #{e.message}")
      raise
    end
  end
end
