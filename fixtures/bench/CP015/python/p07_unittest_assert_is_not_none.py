import unittest

from inventory.repository import SkuRepository
from inventory.testing import seeded_connection


class SkuRepositoryTests(unittest.TestCase):
    def setUp(self):
        self.conn = seeded_connection("skus_small.sql")
        self.repo = SkuRepository(self.conn)

    def tearDown(self):
        self.conn.close()

    def test_find_by_code_returns_sku(self):
        sku = self.repo.find_by_code("BX-1042")
        self.assertIsNotNone(sku)
        self.assertIsNotNone(sku.price)
        self.assertIsNotNone(sku.warehouse)
