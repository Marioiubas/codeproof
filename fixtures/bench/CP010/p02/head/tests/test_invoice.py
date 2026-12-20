from decimal import Decimal

from billing.invoice import Invoice


# @req(BILL-03)
def test_invoice_total_sums_lines():
    inv = Invoice("INV-7")
    inv.add(Decimal("40.00"))
    inv.add(Decimal("2.50"))
    assert inv.total() == Decimal("42.50")
    assert inv.number == "INV-7"
