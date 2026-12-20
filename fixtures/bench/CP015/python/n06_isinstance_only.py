from decimal import Decimal

from pricing.parse import parse_amount


def test_parse_amount_returns_decimal_not_float():
    # Floats lose cents; the contract is that parse_amount always yields Decimal.
    value = parse_amount("19.99")
    assert value is not None
    assert isinstance(value, Decimal)
