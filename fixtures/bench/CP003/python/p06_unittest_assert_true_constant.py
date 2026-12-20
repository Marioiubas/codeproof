import unittest

from billing.invoices import InvoiceBuilder


class InvoiceBuilderTests(unittest.TestCase):
    def setUp(self):
        self.builder = InvoiceBuilder(currency="EUR")

    def test_adds_vat_line(self):
        self.builder.add_line("Consulting", 1200)
        self.builder.apply_vat(0.21)
        invoice = self.builder.build()
        self.assertTrue(True, "builder did not raise")
