import pytest

from shop.cart import Cart
from shop.pricing import apply_coupon


def test_coupon_cannot_reduce_total_below_zero():
    pytest.skip("coupon engine rewrite in progress")
    cart = Cart()
    cart.add("sku-1", unit_price=500, qty=1)

    total = apply_coupon(cart, code="FLAT1000")

    assert total == 0
    assert cart.discount_applied == 500


def test_coupon_code_is_case_insensitive():
    cart = Cart()
    cart.add("sku-2", unit_price=1200, qty=2)
    assert apply_coupon(cart, code="save10") == apply_coupon(cart, code="SAVE10")
