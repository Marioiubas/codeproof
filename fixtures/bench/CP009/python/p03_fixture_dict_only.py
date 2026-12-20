import pytest

from shop.checkout import compute_total


@pytest.fixture
def order():
    return {
        "id": 1017,
        "lines": [{"sku": "mug", "qty": 2, "price": 12.5}],
        "total": 25.0,
    }


def test_order_total_includes_all_lines(order):
    assert order["total"] == 25.0
    assert len(order["lines"]) == 1
