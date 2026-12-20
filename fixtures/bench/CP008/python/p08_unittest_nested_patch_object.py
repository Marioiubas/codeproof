import unittest
from unittest import mock

from billing import invoices
from billing.invoices import InvoiceService


class InvoiceServiceTest(unittest.TestCase):
    def test_issue_applies_tax_and_emails_pdf(self):
        service = InvoiceService()
        with mock.patch.object(invoices, "load_customer") as load_customer, \
                mock.patch.object(invoices, "tax_rate_for") as tax_rate_for, \
                mock.patch.object(invoices, "next_invoice_number") as next_number, \
                mock.patch.object(invoices, "render_pdf") as render_pdf, \
                mock.patch.object(invoices, "send_email") as send_email:
            load_customer.return_value = mock.Mock(country="DE", email="kunde@example.de")
            tax_rate_for.return_value = 0.19
            next_number.return_value = "INV-0042"
            render_pdf.return_value = b"%PDF"

            invoice = service.issue(customer_id=3, net_cents=10_000)

        self.assertEqual(invoice.number, "INV-0042")
        self.assertEqual(invoice.gross_cents, 11_900)
        send_email.assert_called_once_with("kunde@example.de", b"%PDF")
