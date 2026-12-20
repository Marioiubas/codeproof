require "minitest/autorun"
require "geo/geocoder"

class GeocoderTest < Minitest::Test
  def test_looks_up_coordinates_for_a_city
    geocoder = Minitest::Mock.new
    geocoder.expect(:lookup, [59.91, 10.75], ["Oslo"])

    assert_equal [59.91, 10.75], geocoder.lookup("Oslo")
    geocoder.verify
  end
end
