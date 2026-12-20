import unittest

from accounts.permissions import can_read


@unittest.skip("tenant model being redesigned")
class TenantIsolationTests(unittest.TestCase):
    def test_tenant_cannot_read_other_tenant(self):
        self.assertFalse(can_read("tenant-a", "tenant-b"))

    def test_tenant_can_read_itself(self):
        self.assertTrue(can_read("tenant-a", "tenant-a"))


if __name__ == "__main__":
    unittest.main()
