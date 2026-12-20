module Billing
  Plan = Struct.new(:code, :price_cents) do
    def monthly?
      code.end_with?('_monthly')
    end
  end
end
