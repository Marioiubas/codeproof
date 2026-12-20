from dataclasses import dataclass
from decimal import Decimal


@dataclass
class LineItem:
    sku: str
    unit_price: Decimal
    quantity: int


def subtotal(items: list[LineItem]) -> Decimal:
    return sum((i.unit_price * i.quantity for i in items), Decimal("0"))


def sales_tax(items: list[LineItem], region: str) -> Decimal:
    # TODO: apply the per-region tax tables
    return Decimal("0")
