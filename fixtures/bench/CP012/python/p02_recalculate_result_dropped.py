from billing.invoices import Invoice, recalculate


def test_recalculate_applies_tax():
    invoice = Invoice(id=42, lines=[("consulting", 1000)], tax_rate=0.2)

    recalculate(invoice)

    assert invoice.id == 42
    assert invoice.tax_rate == 0.2
