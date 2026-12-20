import pytest

from app.shipping_fee import shipping_fee


# @req(SHIP-04)
@pytest.mark.parametrize(
    "subtotal, country, express, expected",
    [
        (6000, "DE", False, 0),
        (1000, "US", True, 3000),
        (1000, "AT", False, 495),
    ],
)
def test_shipping_fee(subtotal, country, express, expected):
    assert shipping_fee(subtotal, country, express) == expected


# @req(SHIP-04)
def test_empty_order_is_rejected():
    with pytest.raises(ValueError):
        shipping_fee(0, "DE")
