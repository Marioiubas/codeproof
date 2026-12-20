BULK_THRESHOLD = 10
BULK_DISCOUNT = 0.15


def unit_price(base: float, quantity: int) -> float:
    if quantity >= BULK_THRESHOLD:
        return round(base * (1 - BULK_DISCOUNT), 2)
    return base


def line_total(base: float, quantity: int) -> float:
    return round(unit_price(base, quantity) * quantity, 2)
