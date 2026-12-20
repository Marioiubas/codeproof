from app.pricing_v1 import line_total


# @req(PRICE-05)
def test_bulk_order_is_discounted():
    assert line_total(2.0, 20) == 36.0
    assert line_total(2.0, 5) == 10.0
