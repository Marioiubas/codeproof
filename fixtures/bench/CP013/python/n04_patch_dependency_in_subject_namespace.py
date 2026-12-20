from unittest.mock import patch

from orders import service


@patch("orders.service.send_email")
def test_place_order_totals_lines_and_notifies(mock_send_email):
    order = service.place_order(
        customer="ann@example.com",
        lines=[{"sku": "A", "price": 10, "qty": 2}, {"sku": "B", "price": 5, "qty": 2}],
    )

    assert order.total == 30
    assert order.status == "placed"
    mock_send_email.assert_called_once_with("ann@example.com", "Order placed: 30")
