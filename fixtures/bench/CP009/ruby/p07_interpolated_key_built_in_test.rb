require "minitest/autorun"
require "cache/key_builder"

class KeyBuilderTest < Minitest::Test
  PREFIX = "user".freeze

  def setup
    @builder = Cache::KeyBuilder.new(PREFIX)
  end

  def test_builds_profile_keys
    user_id = 42
    key = "#{PREFIX}:#{user_id}:profile"

    assert_equal "user:42:profile", key
  end
end
