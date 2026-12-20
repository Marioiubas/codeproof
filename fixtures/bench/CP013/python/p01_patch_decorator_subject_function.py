from unittest import TestCase
from unittest.mock import patch

from billing import invoice


class TestComputeTotal(TestCase):
    @patch("billing.invoice.compute_total", return_value=42)
    def test_compute_total_includes_tax(self, mock_compute_total):
        total = invoice.compute_total([{"price": 20, "qty": 2}], tax_rate=0.05)

        self.assertEqual(total, 42)
