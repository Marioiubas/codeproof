from cart.discounts import apply_coupon


def test_coupon_reduces_line_prices_in_place():
    lines = [{"sku": "a", "price": 100}, {"sku": "b", "price": 50}]

    apply_coupon(lines, "TENOFF")

    assert [line["price"] for line in lines] == [90, 45]
