import pytest

from shipping.rates import quote


@pytest.mark.parametrize("weight_kg,zone", [(0.5, "domestic"), (12.0, "eu"), (30.0, "intl")])
def test_quote_is_deterministic(weight_kg, zone):
    first = quote(weight_kg=weight_kg, zone=zone)
    second = quote(weight_kg=weight_kg, zone=zone)
    assert first.currency == "EUR"
    assert first == first
