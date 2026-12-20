from app.shipping_fee import shipping_fee


# @req(SHIP-04)
def test_domestic_order_above_threshold_ships_free():
    assert shipping_fee(6000, "DE") == 0


# @req(SHIP-04)
def test_express_international_is_doubled():
    assert shipping_fee(1000, "US", express=True) == 3000
