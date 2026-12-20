require "test_helper"

class SettingsTest < Minitest::Test
  def test_dup_is_a_deep_copy
    original = Settings.new(tags: ["a"])
    copy = original.dup
    refute_same original, copy
    refute_same original.tags, copy.tags
    assert_equal original, copy
  end
end
