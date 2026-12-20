require "minitest/autorun"
require "auth/token"

class TokenTest < Minitest::Test
  def test_a_token_is_expired_one_second_after_its_expiry
    token = Auth::Token.new(subject: "u1", expires_at: Time.utc(2026, 1, 1, 0, 0, 0))

    Time.stub(:now, Time.utc(2026, 1, 1, 0, 0, 1)) do
      assert token.expired?
    end
  end
end
