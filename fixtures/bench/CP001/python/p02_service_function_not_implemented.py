from decimal import Decimal

from .models import Order, Refund
from .gateway import gateway_client


def capture(order: Order) -> str:
    response = gateway_client().capture(order.payment_intent_id, amount=order.total)
    order.mark_captured(response["id"])
    return response["id"]


def refund(order: Order, amount: Decimal | None = None) -> Refund:
    raise NotImplementedError
