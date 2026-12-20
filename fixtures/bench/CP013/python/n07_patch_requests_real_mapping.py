from unittest import TestCase
from unittest.mock import Mock, patch

from repostats import github


class GetStarsTest(TestCase):
    @patch("repostats.github.requests.get")
    def test_get_stars_reads_stargazers_count(self, mock_get):
        mock_get.return_value = Mock(status_code=200, json=lambda: {"stargazers_count": 42})

        stars = github.get_stars("octo/hello")

        self.assertEqual(stars, 42)
        mock_get.assert_called_once_with("https://api.github.com/repos/octo/hello", timeout=10)

    @patch("repostats.github.requests.get")
    def test_get_stars_returns_zero_for_missing_repo(self, mock_get):
        mock_get.return_value = Mock(status_code=404, json=lambda: {})

        self.assertEqual(github.get_stars("octo/missing"), 0)
