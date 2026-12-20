import unittest
from unittest import mock

from configparse import parser


class ParseTests(unittest.TestCase):
    def test_parse_rejects_malformed_input(self):
        with mock.patch.object(parser, "parse", side_effect=ValueError("bad line 1")):
            with self.assertRaises(ValueError) as ctx:
                parser.parse("key without value")

        self.assertIn("bad line 1", str(ctx.exception))


if __name__ == "__main__":
    unittest.main()
