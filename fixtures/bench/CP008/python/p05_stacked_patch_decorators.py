from unittest.mock import patch

from orders.fulfil import fulfil_order


@patch("orders.fulfil.notify_customer")
@patch("orders.fulfil.create_shipment")
@patch("orders.fulfil.charge_card")
@patch("orders.fulfil.reserve_stock")
@patch("orders.fulfil.load_order")
def test_fulfil_order_happy_path(load_order, reserve_stock, charge_card, create_shipment, notify_customer):
    load_order.return_value = {"id": 7, "sku": "A-1", "qty": 2, "customer": "c-9", "total": 40}
    reserve_stock.return_value = True
    charge_card.return_value = {"status": "succeeded", "charge_id": "ch_1"}
    create_shipment.return_value = {"tracking": "TRK123"}

    result = fulfil_order(7)

    assert result == {"order": 7, "tracking": "TRK123"}
    charge_card.assert_called_once_with("c-9", 40)
    notify_customer.assert_called_once_with("c-9", "TRK123")
