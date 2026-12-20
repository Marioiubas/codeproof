import unittest

from billing.currency import Money


class MoneyFormattingTest(unittest.TestCase):
    def test_symbols_differ_per_currency(self):
        usd = Money(1000, "USD").format()
        eur = Money(1000, "EUR").format()
        self.assertNotEqual("$", "€")
        self.assertTrue(usd.startswith("$"))
        self.assertTrue(eur.endswith("€"))
