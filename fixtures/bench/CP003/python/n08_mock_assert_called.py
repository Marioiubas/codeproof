from unittest import mock

from shop.checkout import complete_order


def test_complete_order_emits_receipt(order_factory):
    order = order_factory(total_cents=4599)
    mailer = mock.Mock()
    complete_order(order, mailer=mailer)
    mailer.send_receipt.assert_called_once_with(order.customer_email, order.id)
