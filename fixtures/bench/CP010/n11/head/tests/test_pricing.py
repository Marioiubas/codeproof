from app import pricing


# @req(PRICE-05)
def test_bulk_threshold_is_ten_units():
    assert pricing.BULK_THRESHOLD == 10
