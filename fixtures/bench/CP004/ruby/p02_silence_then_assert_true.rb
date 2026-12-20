require_relative "test_helper"

class SafelyTest < Minitest::Test
  def test_silence
    safely(silence: StandardError) { raise Safely::TestError, "Boom" }
    assert true
  end
end
