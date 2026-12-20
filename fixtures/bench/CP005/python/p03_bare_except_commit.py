from decimal import Decimal

from django.db import transaction

from orders.models import Order, OrderLine


def place_order(customer, cart):
    order = Order(customer=customer, total=Decimal("0"))
    try:
        with transaction.atomic():
            order.save()
            for item in cart.items():
                OrderLine.objects.create(order=order, sku=item.sku, qty=item.qty)
                order.total += item.price * item.qty
            order.save(update_fields=["total"])
    except:
        pass
    return order
