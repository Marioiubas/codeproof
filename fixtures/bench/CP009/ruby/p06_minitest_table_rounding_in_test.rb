require "minitest/autorun"
require "pricing/rounder"

class PriceRounderTest < Minitest::Test
  CASES = {
    10.004 => 1000,
    10.005 => 1001,
    0.994 => 99
  }.freeze

  def test_rounds_to_whole_cents
    CASES.each do |amount, expected_cents|
      cents = (amount * 100).round
      assert_equal expected_cents, cents, "for #{amount}"
    end
  end
end
