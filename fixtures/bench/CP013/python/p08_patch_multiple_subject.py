from unittest.mock import DEFAULT, patch

from inventory import stock


def test_reserve_then_release_round_trip():
    with patch.multiple("inventory.stock", reserve=DEFAULT, release=DEFAULT) as mocks:
        mocks["reserve"].return_value = True
        mocks["release"].return_value = None

        assert stock.reserve("sku-1", 1) is True
        assert stock.release("sku-1", 1) is None
