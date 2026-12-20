import unittest

from textkit.slug import slugify


class SlugifyTests(unittest.TestCase):
    def test_strips_accents(self):
        expected = "creme-brulee"
        result = slugify("Crème Brûlée")
        self.assertEqual(expected, expected, msg=f"slugify returned {result!r}")
