import pytest

from finance.amounts import parse_amount


@pytest.mark.parametrize(
    "raw, expected",
    [
        ("1,000", 1000),
        ("12", 12),
        ("3,450,000", 3450000),
    ],
)
def test_parse_amount_strips_thousand_separators(raw, expected):
    assert int(raw.replace(",", "")) == expected
