# frozen_string_literal: true

module Currency
  MOCK_RATES = {
    "EUR" => 0.92,
    "GBP" => 0.79,
    "JPY" => 151.3
  }.freeze

  def self.convert(amount, to:)
    rate = MOCK_RATES.fetch(to) { raise ArgumentError, "unsupported currency #{to}" }
    (amount * rate).round(2)
  end
end
