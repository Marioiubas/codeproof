require "minitest/autorun"
require_relative "../lib/config_loader"

class ConfigLoaderTest < Minitest::Test
  def test_missing_file_raises
    begin
      ConfigLoader.load("/does/not/exist.yml")
      flunk "expected ConfigLoader::NotFound"
    rescue ConfigLoader::NotFound => e
      assert_includes e.message, "exist.yml"
    end
  end
end
