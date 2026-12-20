from decimal import Decimal
from unittest.mock import Mock

import pytest

from billing.invoices import settle_invoice


@pytest.fixture
def mock_gateway():
    gateway = Mock()
    gateway.charge.return_value = {"id": "ch_1", "status": "succeeded"}
    return gateway


def test_settle_invoice_charges_the_balance(mock_gateway):
    invoice = settle_invoice(invoice_id=42, amount=Decimal("19.99"), gateway=mock_gateway)
    mock_gateway.charge.assert_called_once_with(amount=Decimal("19.99"), reference="inv-42")
    assert invoice.status == "paid"
