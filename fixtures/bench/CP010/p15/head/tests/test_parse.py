import pytest

from geo.parse import parse_point


# @req(GEO-01)
def test_parse_point_reads_lat_lon():
    assert parse_point("51.5,-0.12") == (51.5, -0.12)


# @req(GEO-01)
def test_parse_point_rejects_out_of_range():
    with pytest.raises(ValueError):
        parse_point("95,10")
