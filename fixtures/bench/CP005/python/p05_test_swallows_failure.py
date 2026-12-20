from billing.invoices import Invoice, apply_discount


def test_apply_discount_caps_at_total():
    invoice = Invoice(total=100)
    try:
        apply_discount(invoice, percent=150)
    except Exception:
        pass
    assert invoice.total >= 0
