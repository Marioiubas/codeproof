from decimal import Decimal

from billing.late_fee import late_fee


# @req(BILL-03)
def test_fee_is_capped_at_ten_percent():
    assert late_fee(Decimal("100"), 60) == Decimal("10.00")
    assert late_fee(Decimal("100"), 4) == Decimal("2.000")


# @req(BILL-03)
def test_no_fee_when_paid_on_time():
    assert late_fee(Decimal("100"), 0) == Decimal("0")
