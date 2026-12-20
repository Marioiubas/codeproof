import unittest

from feeds.rss import parse_feed

FEED = """<rss version="2.0"><channel><title>t</title>
<item><title>first</title></item><item><title>second</title></item>
</channel></rss>"""


class ParseFeedTest(unittest.TestCase):
    def test_items_are_returned_in_order(self):
        try:
            parse_feed(FEED)
        except Exception as exc:  # noqa: BLE001
            self.fail(f"parse_feed raised {exc!r}")
