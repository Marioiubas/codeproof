import unittest


class MagnitudeTest(unittest.TestCase):

    def test_oov_subword_long_key(self):
        self.vectors_sw.query('ab' * 1026)
        # Previous line should not fail
        self.assertTrue(True)
