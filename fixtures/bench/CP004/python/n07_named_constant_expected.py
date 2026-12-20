import unittest

from limits import DEFAULT_PAGE_SIZE, MAX_PAGE_SIZE
from limits.paging import clamp_page_size


class PageSizeTests(unittest.TestCase):
    def test_defaults(self):
        self.assertEqual(DEFAULT_PAGE_SIZE, 50)
        self.assertEqual(clamp_page_size(10_000), MAX_PAGE_SIZE)
        self.assertTrue(DEFAULT_PAGE_SIZE <= MAX_PAGE_SIZE)
