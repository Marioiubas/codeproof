require "minitest/autorun"
require_relative "../lib/semver"

class SemverCompareTest < Minitest::Test
  def test_prerelease_sorts_before_release
    assert_operator Semver.parse("1.0.0-rc.1"), :<, Semver.parse("1.0.0")
    refute_equal "1.0.0-rc.1", "1.0.0"
  end
end
