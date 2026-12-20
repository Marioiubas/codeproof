from unittest.mock import patch

from shipping import rates


@patch("shipping.rates.quote")
def test_quote_uses_weight_and_zone(mock_quote):
    mock_quote.return_value = 12.5

    price = rates.quote(weight_kg=2, zone="EU")

    mock_quote.assert_called_once_with(weight_kg=2, zone="EU")
    assert price == 12.5
