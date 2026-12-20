module Billing
  module Proration
    module_function

    def credit_cents(price_cents, days_used, days_in_period)
      unused = days_in_period - days_used
      (price_cents * unused / days_in_period.to_f).round
    end

    def upgrade_charge_cents(old_cents, new_cents, days_used, days_in_period)
      charge = credit_cents(new_cents, days_used, days_in_period) - credit_cents(old_cents, days_used, days_in_period)
      charge.negative? ? 0 : charge
    end
  end
end
