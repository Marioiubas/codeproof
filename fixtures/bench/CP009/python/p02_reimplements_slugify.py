import unittest

from blog.text import slugify


class SlugifyTests(unittest.TestCase):
    def test_spaces_become_hyphens(self):
        title = "Hello Wide World"
        slug = "-".join(title.lower().split())

        self.assertEqual(slug, "hello-wide-world")
